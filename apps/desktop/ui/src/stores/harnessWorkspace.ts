import { defineStore } from "pinia";
import { computed } from "vue";
import axios from "axios";
import type { HarnessProject, HarnessProjectSettings } from "@coda/harness";
import { clientApi } from "@coda/contracts/clientApi";
import type { HarnessProjectEdit } from "@coda/contracts/clientPolicy";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { patchLocalSettings, queueSettingsChange, settings, settingsStorage } from "@/stores/settings";

export type HarnessWorkspaceProject = HarnessProject & {
  lastOpenedAt: number;
};

const projectKey = "coda.harness.projectList";
type ProjectState = { project: HarnessWorkspaceProject | null; projectList: HarnessWorkspaceProject[]; revision?: string };

function folderDisplayName(directory: string): string {
  return directory.split(/[\\/]/).filter(Boolean).at(-1) || directory;
}

// 保留逐目录登记，接力、会话和 Git 仍能直接按目录查找。
function projectFolders(name: string, directories: readonly string[], previous: HarnessWorkspaceProject[]) {
  const opened = new Map(previous.map(item => [item.directory, item.lastOpenedAt]));
  return directories.map((directory, index): HarnessWorkspaceProject => ({
    directory,
    name: index ? `${name} · ${folderDisplayName(directory)}` : name,
    lastOpenedAt: opened.get(directory) ?? 0,
    ...(index ? { primaryDirectory: directories[0] } : {}),
  }));
}

// Coda Harness 独立工程列表（与 Work 的 coda.projectList 完全隔离）：
// 仅电脑保存的本机列表可经可信 Harness 接力选择，不创建 .coda.json，不写入 Work 首页或普通接力列表。
export const useHarnessWorkspaceStore = defineStore("harnessWorkspace", () => {
  // 迁移旧缓存后直接跟随跨窗口重新拉取的设置，避免收回独立窗口时再写回旧列表。
  try { settingsStorage.getItem(projectKey); } catch { /* 旧缓存不可读时沿用宿主设置。 */ }
  const state = computed(() => (settings.value.stores as Record<string, ProjectState> | undefined)?.[projectKey]);
  const project = computed(() => state.value?.project ?? null);
  const projectList = computed(() => state.value?.projectList ?? []);

  function save(projectList: HarnessWorkspaceProject[], project: HarnessWorkspaceProject | null) {
    settingsStorage.setItem(projectKey, JSON.stringify({ projectList, project, revision: state.value?.revision }));
  }

  async function checkDirectory(path: string, signal?: AbortSignal): Promise<string> {
    const { data } = await axios.get<{ code: number; data?: { directory: string }; message?: string }>("/api/workspaces/check", {
      params: { directory: path },
      headers: { "x-coda-workspace": "1" },
      signal,
    });
    signal?.throwIfAborted();
    if (data.code !== 200 || !data.data?.directory) {
      throw new Error(data.message || "项目目录校验失败");
    }
    return data.data.directory;
  }

  async function addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory = path, activate = true) {
    const wasRegistered = projectList.value.some(item => item.directory === previousDirectory);
    const checkedDirectory = await checkDirectory(path, signal);
    signal?.throwIfAborted();
    // 收回独立窗口时，旧目录的校验可能晚于新设置返回。不能把已移除的目录当成新项目。
    if (wasRegistered && !projectList.value.some(item => item.directory === previousDirectory)) {
      throw new Error("项目位置已更新，请从项目列表重新打开");
    }
    const existingIndex = projectList.value.findIndex(item => item.directory === checkedDirectory);
    const previousIndex = previousDirectory !== checkedDirectory
      ? projectList.value.findIndex(item => item.directory === previousDirectory)
      : -1;
    if (previousIndex >= 0 && (projectList.value[previousIndex]?.primaryDirectory
      || projectList.value.some(item => item.primaryDirectory === previousDirectory))) {
      throw new Error("文件夹位置已变化，请在本地项目设置中重新选择");
    }
    const existing = existingIndex >= 0
      ? projectList.value[existingIndex]
      : (previousIndex >= 0 ? projectList.value[previousIndex] : undefined);
    const opened: HarnessWorkspaceProject = {
      ...existing,
      directory: checkedDirectory,
      name: name?.trim() || existing?.name || folderDisplayName(checkedDirectory),
      lastOpenedAt: Date.now(),
    };

    const next = [...projectList.value];
    if (existingIndex >= 0) {
      next[existingIndex] = opened;
      if (previousIndex >= 0 && previousIndex !== existingIndex) {
        next.splice(previousIndex, 1);
      }
    } else if (previousIndex >= 0) {
      next[previousIndex] = opened;
    } else {
      next.push(opened);
    }
    save(next, activate ? opened : project.value);
    return { project: opened };
  }

  function replaceProject(primary: string, folders: HarnessWorkspaceProject[]) {
    const list = projectList.value;
    const index = list.findIndex(item => item.directory === primary);
    if (index < 0) throw new Error("项目已移除");
    const next = list.filter(item => item.directory !== primary && item.primaryDirectory !== primary);
    next.splice(index, 0, ...folders);
    const current = project.value;
    save(next, current ? next.find(item => item.directory === current.directory) ?? folders[0] ?? next[0] ?? null : null);
  }

  async function prepareProjectUpdate(original: HarnessProjectSettings, next: HarnessProjectSettings, signal: AbortSignal) {
    const primary = original.directories[0];
    const name = next.name.trim();
    if (!primary || !name || !next.directories.length) throw new Error("请填写项目名称并保留至少一个文件夹");
    const directories = await Promise.all(next.directories.map(async path => {
      try {
        return await checkDirectory(path, signal);
      } catch (error) {
        if (!axios.isAxiosError<{ message?: string }>(error)) throw error;
        throw new Error(`${folderDisplayName(path)}：${error.response?.data?.message || "项目目录校验失败"}`);
      }
    }));
    if (new Set(directories).size !== directories.length) throw new Error("项目位置包含重复的文件夹");
    // 本机文件夹选择器已返回规范目录。保存时不能跟随后来替换的链接改绑到另一处。
    if (directories.some((dir, index) => dir !== next.directories[index])) {
      throw new Error("文件夹位置已变化，请重新选择");
    }

    // 页面确认放弃未保存编辑后再提交，期间工程可能已被归档或被其他入口打开。
    async function apply() {
      signal.throwIfAborted();
      const previous = projectList.value.filter(item => (item.primaryDirectory ?? item.directory) === primary);
      if (previous[0]?.name !== original.name || previous.length !== original.directories.length
        || previous.some((item, index) => item.directory !== original.directories[index])) {
        throw new Error("项目已变化，请重新打开本地项目设置");
      }
      const conflict = projectList.value.find(item => directories.includes(item.directory) && !previous.includes(item));
      if (conflict) throw new Error(`文件夹已属于项目「${conflict.name}」`);
      const edit: HarnessProjectEdit = {
        original: [...original.directories], oldName: original.name, name,
        folders: directories.map((directory, index) => ({ directory, origin: next.origins?.[index] })),
      };
      return queueSettingsChange(async () => {
        signal.throwIfAborted();
        type Saved = { workspace: ProjectState; archived?: Record<string, string[]> };
        const { data } = await axios.post<{ code: number; data: Saved; message?: string }>(
          clientApi.harnessProjectEdit.path, edit, { headers: { "x-coda-desktop": "1", "x-coda-workspace": "1" } },
        ).catch(error => {
          throw new Error(axios.isAxiosError(error) && error.response?.data?.message || "保存本地项目设置失败");
        });
        if (data.code !== 200) throw new Error(data.message || "保存本地项目设置失败");
        patchLocalSettings({ stores: { ...settings.value.stores as Record<string, unknown>, [projectKey]: data.data.workspace } });
        window.dispatchEvent(new Event("coda:settings-saved"));
        return data.data.archived ?? {};
      });
    }
    return { directories, apply };
  }

  function removeProject(path: string, wholeProject = false) {
    const target = projectList.value.find(item => item.directory === path);
    if (!target) return;
    const primary = target.primaryDirectory ?? path;
    const previous = projectList.value.filter(item => (item.primaryDirectory ?? item.directory) === primary);
    const remaining = wholeProject ? [] : previous.filter(item => item.directory !== path);
    replaceProject(primary, projectFolders(previous[0]!.name, remaining.map(item => item.directory), previous));
  }

  return {
    project,
    projectList,
    addProject,
    prepareProjectUpdate: isDesktop && !isRemoteConnection ? prepareProjectUpdate : undefined,
    removeProject,
  };
});
