use super::*;
use crate::{
    approval::ApprovedCall,
    files::{FilePolicyProvider, ImageOptions, WorkspaceFiles},
    memory::{MemoryContext, MemoryEmbedder, MemoryStore},
    shell::{ShellMode, ShellRequest, runShell},
};
use coda_contracts::KernelToolResult;
use std::path::PathBuf;

// 保留已有的驱动侧导出路径。
pub use crate::files::FilePolicySnapshot as DriverFilePolicy;

pub struct FileExecutor {
    pub files: Arc<WorkspaceFiles>,
    pub policy: FilePolicyProvider,
    pub image: ImageOptions,
}
fn fileResult(result: Result<Value>) -> Result<KernelToolResult> {
    toolResult(result.unwrap_or_else(
        |e| json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
    ))
}
fn finished(approved: &ApprovedCall, result: Result<Value>) -> Result<KernelToolResult> {
    Ok(approved.finish(fileResult(result)?, false))
}
#[async_trait]
impl ApprovedExecutor for FileExecutor {
    fn effect(&self, name: &str) -> ToolEffect {
        ToolEffect::files(name)
    }
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        let files = self.files.clone();
        let policy = self.policy.clone();
        let image = self.image;
        let current = tokio::task::spawn_blocking(move || policy()).await??;
        approved.checkActive()?;
        let result = files
            .executeAsync(
                approved.name().to_owned(),
                approved.params().clone(),
                current,
                image,
                cancel,
            )
            .await
            .map_err(anyhow::Error::msg);
        finished(&approved, result)
    }
}
pub struct ShellExecutor {
    pub cwd: PathBuf,
    pub shellPath: Option<PathBuf>,
    pub mode: ShellMode,
}
#[async_trait]
impl ApprovedExecutor for ShellExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let (cwd, path, mode) = (self.cwd.clone(), self.shellPath.clone(), self.mode);
        tokio::task::spawn_blocking(move || {
            approved.checkActive()?;
            ensure!(approved.name() == "bash", "TOOL_NOT_ACTIVE");
            let args = approved.params();
            let command = args["command"]
                .as_str()
                .ok_or_else(|| anyhow!("INVALID_COMMAND"))?;
            let timeout = args
                .get("timeout")
                .map(|v| v.as_f64().ok_or_else(|| anyhow!("INVALID_TIMEOUT")))
                .transpose()?;
            let result = runShell(
                ShellRequest {
                    command,
                    cwd: &cwd,
                    shellPath: path.as_deref(),
                    timeout,
                    mode,
                },
                || cancel.is_cancelled() || approved.checkActive().is_err(),
                Some(&mut |v| {
                    if let Ok(part) = toolResult(v) {
                        update(part)
                    }
                }),
            );
            // 正常非零退出仍有进程回执；超时、被中断或丢失进程输出则不能假定未生效。
            if let Err(error) = &result
                && error.kind() != std::io::ErrorKind::InvalidInput
            {
                approved.uncertain();
            }
            finished(&approved, result.map_err(Into::into))
        })
        .await?
    }
}
pub struct MemoryExecutor {
    pub store: Arc<MemoryStore>,
    pub context: MemoryContext,
    pub embedder: Option<Arc<dyn MemoryEmbedder>>,
    /// 权限连接器：检索到的流程类记忆卡记入本轮，任务卡授权据此匹配。
    pub standing: Option<Arc<dyn crate::approval::StandingGrants>>,
}
#[async_trait]
impl ApprovedExecutor for MemoryExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        ensure!(
            approved.name() == "memory" && !cancel.is_cancelled(),
            "TOOL_NOT_ACTIVE"
        );
        let result = self
            .store
            .execute(
                &self.context,
                approved.params().clone(),
                self.embedder.clone(),
            )
            .await;
        if let (Some(standing), Ok(value)) = (&self.standing, &result) {
            let cards = crate::approval::procedureCards(&value["details"]);
            if !cards.is_empty() {
                standing.noteMemoryCards(cards);
            }
        }
        finished(&approved, result.map_err(Into::into))
    }
}
