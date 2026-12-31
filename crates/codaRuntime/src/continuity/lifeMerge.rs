//! 手机协调生活记录的双向交换。每次写入只接受刚才读到的版本，缺项不能表示删除。
use super::transfer;
use crate::{
    life::{
        cloud::{self, direct},
        sync::{self, Head, Index, Progress, Record, Request, Round, Snapshot, block},
    },
    turn::TurnError,
    turnError::turnError,
};
use std::{collections::BTreeSet, path::PathBuf};
use tokio_util::sync::CancellationToken;

/// 到电脑的加密通道，由持有连接的一方提供。
#[async_trait::async_trait]
pub(crate) trait LifeLink: Send + Sync {
    /// 账号、目标和票据都没有变化。
    async fn verify(&self) -> Result<(), TurnError>;
    async fn ask(&self, request: &Request, body: &[u8]) -> Result<Vec<u8>, TurnError>;
}

#[derive(Clone, Copy)]
enum Side {
    Phone,
    Desktop,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Phone => Self::Desktop,
            Self::Desktop => Self::Phone,
        }
    }
}

struct Merge<'a> {
    data: PathBuf,
    peer: String,
    link: &'a dyn LifeLink,
    /// 合并配置与规则时核对本机账号与授权。
    rules: cloud::Host,
    cancel: CancellationToken,
}

fn invalid() -> TurnError {
    crate::life::frame::broken()
}

fn closed() -> TurnError {
    TurnError::busy("请在电脑的「生活 → 设备直连」开启这台手机")
}

/// 生活数据与对话分开同步，不占用对话的同步锁。只在有变化、重新连上或本人要求时调用。
/// 两端都没有新变化时只交换一次进度。`confirm` 用于本人点了立即同步，没有变化也登记核对时间。
pub(crate) async fn synchronizeLife(
    peer: &str,
    link: &dyn LifeLink,
    rules: cloud::Host,
    confirm: bool,
) -> Result<(), TurnError> {
    let cancel = CancellationToken::new();
    let _drop = cancel.clone().drop_guard();
    let merge = Merge {
        data: rules.data.clone(),
        peer: peer.to_owned(),
        link,
        rules,
        cancel,
    };
    merge.run(confirm).await
}

impl Merge<'_> {
    async fn send(
        &self,
        side: Side,
        request: Request,
        body: &[u8],
    ) -> Result<Vec<u8>, TurnError> {
        if !sync::allowed(&self.data, &self.peer) {
            return Err(TurnError::busy("本机生活同步授权已变化"));
        }
        self.link.verify().await?;
        let result = match side {
            Side::Desktop => self.link.ask(&request, body).await?,
            Side::Phone => self.local(request, body.to_vec()).await?,
        };
        self.link.verify().await?;
        Ok(result)
    }

    async fn local(&self, request: Request, body: Vec<u8>) -> Result<Vec<u8>, TurnError> {
        // 同步被取消后，最后一次写入可能还在阻塞线程上。本机清理靠这把锁等它结束。
        let guard = transfer::writes.lock().await;
        let (data, peer) = (self.data.clone(), self.peer.clone());
        let cancel = self.cancel.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            sync::exchange(&data, &peer, request, &body, &cancel)
        })
        .await
        .map_err(turnError)?
    }

    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        side: Side,
        request: Request,
    ) -> Result<T, TurnError> {
        let response = self.send(side, request, &[]).await?;
        serde_json::from_slice(&response).map_err(|_| TurnError::bad("生活同步内容无效"))
    }

    /// 从接收端已有的位置接着传。原件按摘要识别，换会话或换记录都能续上。
    async fn copyOriginal(&self, from: Side, digest: &str, size: i64) -> Result<(), TurnError> {
        let to = from.opposite();
        let digest = digest.to_owned();
        let size = u64::try_from(size).map_err(|_| invalid())?;
        let progress: Progress =
            self.ask(to, Request::Staged { digest: digest.clone() }).await?;
        if progress.ready {
            return Ok(());
        }
        // 暂存超过声明大小时从头接收。
        let mut offset = if progress.offset > size { 0 } else { progress.offset };
        while offset < size {
            let request = Request::Original { digest: digest.clone(), offset };
            let bytes = self.send(from, request, &[]).await?;
            if bytes.is_empty() || bytes.len() > block || offset + bytes.len() as u64 > size {
                return Err(invalid());
            }
            let request = Request::Stage { digest: digest.clone(), offset };
            self.send(to, request, &bytes).await?;
            offset += bytes.len() as u64;
        }
        Ok(())
    }

    async fn copy(
        &self,
        from: Side,
        id: &str,
        source: &Head,
        target: Option<&Head>,
    ) -> Result<(), TurnError> {
        let (id, revision) = (id.to_owned(), source.revision.clone());
        let expected = target.map(|head| head.revision.clone());
        let write = if source.deleted {
            Request::Remove {
                id,
                expected: expected.ok_or_else(invalid)?,
                revision,
            }
        } else {
            let request = Request::Record { id: id.clone(), revision };
            let record: Record = self.ask(from, request).await?;
            if let Some(asset) = &record.entry.asset {
                self.copyOriginal(from, &asset.digest, asset.size).await?;
            }
            Request::Store {
                id,
                expected,
                record: Box::new(record),
            }
        };
        self.send(from.opposite(), write, &[]).await?;
        Ok(())
    }

    /// 返回是否已对齐。来源缺少原件时跳过，留待以后补齐。
    async fn pair(
        &self,
        id: &str,
        phone: Option<&Head>,
        desktop: Option<&Head>,
    ) -> Result<bool, TurnError> {
        let revision = match (phone, desktop) {
            (Some(p), Some(d)) if p.revision == d.revision && p.deleted == d.deleted => {
                if p.missing {
                    self.copy(Side::Desktop, id, d, Some(p)).await?;
                } else if d.missing {
                    self.copy(Side::Phone, id, p, Some(d)).await?;
                }
                &p.revision
            }
            (Some(p), Some(d)) if p.deleted && d.deleted => return Ok(true),
            // 同一主账先经云端到达时，直连应由持有原件的一端补齐整条。独立编辑仍走冲突处理。
            (Some(p), Some(d)) if p.completes(d) || d.completes(p) => {
                let (from, source, target) = if p.completes(d) {
                    (Side::Phone, p, d)
                } else {
                    (Side::Desktop, d, p)
                };
                if source.missing {
                    return Ok(false);
                }
                self.copy(from, id, source, Some(target)).await?;
                &source.revision
            }
            (Some(p), Some(d)) => {
                // 接收内容与接收方基线已在同一事务落盘。即使回执丢失，后续编辑仍可沿该版本前进。
                let mut phoneChanged = p.confirmed.as_ref() != Some(&p.revision)
                    && d.confirmed.as_ref() != Some(&p.revision);
                let mut desktopChanged = d.confirmed.as_ref() != Some(&d.revision)
                    && p.confirmed.as_ref() != Some(&d.revision);
                if !phoneChanged && !desktopChanged
                    || (p.deleted || d.deleted) && p.confirmed != d.confirmed
                {
                    phoneChanged = true;
                    desktopChanged = true;
                }
                let usePhone = if phoneChanged && desktopChanged {
                    d.deleted
                } else {
                    phoneChanged
                };
                let (from, source, target) = if usePhone {
                    (Side::Phone, p, d)
                } else {
                    (Side::Desktop, d, p)
                };
                // 只有来源明确缺件才能跳过。接收端待补件时，传输或授权失败仍须上报。
                if source.missing {
                    return Ok(false);
                }
                if phoneChanged && desktopChanged && !p.deleted && !d.deleted {
                    // 先在手机保存冲突副本。中断后同一对修订仍推导出相同的副本标识。
                    let request = Request::Preserve {
                        id: id.to_owned(),
                        revision: p.revision.clone(),
                        other: d.revision.clone(),
                    };
                    self.send(Side::Phone, request, &[]).await?;
                }
                self.copy(from, id, source, Some(target)).await?;
                &source.revision
            }
            (Some(p), None) if !p.deleted => {
                self.copy(Side::Phone, id, p, None).await?;
                &p.revision
            }
            (None, Some(d)) if !d.deleted => {
                self.copy(Side::Desktop, id, d, None).await?;
                &d.revision
            }
            _ => return Ok(true),
        };
        for side in [Side::Desktop, Side::Phone] {
            let request = Request::Confirm {
                id: id.to_owned(),
                revision: revision.clone(),
            };
            self.send(side, request, &[]).await?;
        }
        Ok(true)
    }

    /// 返回仍缺少原件的记录数。
    async fn records(&self, phone: &Index, desktop: &Index) -> Result<i64, TurnError> {
        let ids = phone.keys().chain(desktop.keys()).collect::<BTreeSet<_>>();
        let mut missing = 0;
        for id in ids {
            let p = phone.get(id);
            let d = desktop.get(id);
            match (p, d) {
                (Some(p), Some(d)) if p.deleted && d.deleted => continue,
                (Some(p), Some(d)) if p.missing && d.missing => {
                    missing += 1;
                    continue;
                }
                (Some(p), None) | (None, Some(p)) if p.missing => {
                    missing += 1;
                    continue;
                }
                (Some(p), None) if p.deleted => continue,
                (None, Some(d)) if d.deleted => continue,
                (Some(p), Some(d))
                    if p.revision == d.revision
                        && !p.missing
                        && !d.missing
                        && p.deleted == d.deleted
                        && p.confirmed.as_ref() == Some(&p.revision)
                        && p.confirmed == d.confirmed =>
                {
                    continue;
                }
                _ => (),
            }
            if !self.pair(id, p, d).await? {
                missing += 1;
            }
        }
        Ok(missing)
    }

    /// 配置与规则交给云同步合并器，它要访问对端时经这里走同一条加密通道。
    async fn configuration(&self, offer: &direct::Offer) -> Result<(), TurnError> {
        let (sender, mut calls) = tokio::sync::mpsc::channel::<direct::Call>(1);
        let merge = direct::synchronize(&self.rules, &self.peer, offer, sender);
        tokio::pin!(merge);
        loop {
            tokio::select! {
                biased;
                result = &mut merge => return result,
                Some((request, reply)) = calls.recv() => {
                    let result = self.ask(Side::Desktop, Request::Config { request }).await;
                    let _ = reply.send(result);
                }
            }
        }
    }

    async fn run(&self, confirm: bool) -> Result<(), TurnError> {
        if !sync::allowed(&self.data, &self.peer) {
            return Err(TurnError::bad("请先在本机开启设备直连"));
        }
        let desktop: Option<direct::Standing> = self.ask(Side::Desktop, Request::Probe).await?;
        let desktop = desktop.ok_or_else(closed)?;
        let phone: Option<direct::Standing> = self.ask(Side::Phone, Request::Probe).await?;
        let phone = phone.ok_or_else(invalid)?;
        let recheck = confirm && (phone.missing || desktop.missing);
        if phone.aligned(&desktop) && !recheck {
            if confirm {
                self.finish(phone.stamp, desktop.stamp, None).await?;
            }
            return Ok(());
        }
        // 应用对端内容可能在另一端引出新的变化，核对到两端都没有变化为止。
        let mut disturbed = 0;
        for _ in 0..8 {
            match self.round().await {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                // 交换期间本人又改了内容，或账号恰好在核对中。重新取索引即可，反复遇到时才报错。
                Err(error) if error.status.as_u16() == 409 && disturbed < 2 => disturbed += 1,
                Err(error) => return Err(error),
            }
        }
        Err(TurnError::busy("两端内容仍在变化，稍后继续同步"))
    }

    /// 完整核对一轮，返回两端此后是否都没有新变化。
    async fn round(&self) -> Result<bool, TurnError> {
        let desktop: Option<Snapshot> = self.ask(Side::Desktop, Request::Index).await?;
        let phone: Option<Snapshot> = self.ask(Side::Phone, Request::Index).await?;
        let (phone, desktop) = (phone.ok_or_else(closed)?, desktop.ok_or_else(closed)?);
        let missing = self.records(&phone.records, &desktop.records).await?;
        self.configuration(&desktop.offer).await?;
        let preferences = phone.offer.preferences() && desktop.offer.preferences();
        let round = Some(Round { missing, preferences });
        self.finish(phone.stamp, desktop.stamp, round).await
    }

    /// 登记两端取索引时的序号，返回此后是否都没有新变化。
    async fn finish(
        &self,
        phone: i64,
        desktop: i64,
        round: Option<Round>,
    ) -> Result<bool, TurnError> {
        let request = Request::Finish { stamp: desktop, other: phone, round };
        let there: direct::Standing = self.ask(Side::Desktop, request).await?;
        let request = Request::Finish { stamp: phone, other: desktop, round };
        let here: direct::Standing = self.ask(Side::Phone, request).await?;
        Ok(here.aligned(&there))
    }
}
