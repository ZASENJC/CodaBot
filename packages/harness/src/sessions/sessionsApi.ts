import axios from "axios";
import { harnessSessionsApiBase as base, type SessionLinks } from "@coda/contracts/harnessSessions";

// 会话互通与工作流的页面接口（只给本机桌面窗口）：`key` 是当前会话，`peer` 是对方，都用左栏的会话键。
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

async function send(path: string, body: Record<string, string> = {}): Promise<void> {
  try {
    await axios.post(`${base}${path}`, body, { headers });
  } catch (error) {
    const message = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message : undefined;
    throw new Error(message || "操作失败，请重试");
  }
}

export async function fetchLinks(key: string): Promise<SessionLinks> {
  const { data } = await axios.get<{ data: SessionLinks }>(`${base}/links`, { params: { key }, headers });
  return data.data;
}

/** 放行因来往到上限而暂停的消息。 */
export const resumeLetters = (key: string) => send("/resume", { key });
/** 停下对方这一轮，并撤掉发给它的排队消息。 */
export const stopPeer = (key: string, peer: string) => send("/stop", { key, peer });
/** 撤回两个会话之间的「之后都允许」。 */
export const revokePeer = (key: string, peer: string) => send("/revoke", { key, peer });
export const deliverLetter = (id: string) => send(`/letters/${encodeURIComponent(id)}/deliver`);
export const cancelLetter = (id: string) => send(`/letters/${encodeURIComponent(id)}/cancel`);

const flowAction = (action: "pause" | "resume" | "stop") => (id: string) => send(`/flows/${encodeURIComponent(id)}/${action}`);
/** 不再派新的步骤，在跑的做完为止。 */
export const pauseFlow = flowAction("pause");
/** 重新跑没做完的步骤，远端会话要接管时会先问主人。 */
export const resumeFlow = flowAction("resume");
/** 停下在跑的步骤并结束工作流，之后不能继续。 */
export const stopFlow = flowAction("stop");
