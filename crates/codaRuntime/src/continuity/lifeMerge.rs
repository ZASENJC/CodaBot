//! 手机协调生活记录的双向交换。每次写入只接受刚才读到的版本，缺项不能表示删除。
use super::{Command, Pair, Side, TurnError, chunk, digest, invalid};
use crate::life::{
    cloud::direct,
    sync::{Head, Index, Progress, Record, Request, Round, Snapshot, block},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::BTreeSet;

/// 与对端协商出的记录交换方式。第五版及更早夹带原件，整条重传。
#[derive(Clone, Copy)]
enum Exchange {
    Packets { sources: bool },
    Records,
}

fn opposite(side: Side) -> Side {
    match side {
        Side::Phone => Side::Desktop,
        Side::Desktop => Side::Phone,
    }
}

struct Indexes {
    phone: Index,
    desktop: Index,
    exchange: Exchange,
}

fn unsupported(error: &TurnError) -> bool {
    error.status.as_u16() == 400 && error.message == invalid().message
}

impl Pair<'_> {
    fn sharing(&self) -> bool {
        crate::life::sync::allowed(self.host.dataDir(), &self.peer)
    }

    async fn life(&self, side: Side, request: Request) -> Result<Vec<u8>, TurnError> {
        if !self.sharing() {
            return Err(TurnError::busy("本机生活同步授权已变化"));
        }
        self.send(side, Command::Life { request }).await
    }

    async fn lifeReply<T: serde::de::DeserializeOwned>(
        &self,
        side: Side,
        request: Request,
    ) -> Result<T, TurnError> {
        let response = self.life(side, request).await?;
        serde_json::from_slice(&response).map_err(|_| TurnError::bad("生活同步内容无效"))
    }

    /// 从接收端已有的位置接着传。原件按摘要识别，换会话或换记录都能续上。
    async fn copyOriginal(
        &self,
        from: Side,
        digest: &str,
        size: i64,
    ) -> Result<(), TurnError> {
        let to = opposite(from);
        let digest = digest.to_owned();
        let size = u64::try_from(size).map_err(|_| invalid())?;
        let progress: Progress = self
            .lifeReply(to, Request::Staged { digest: digest.clone() })
            .await?;
        if progress.ready {
            return Ok(());
        }
        // 暂存超过声明大小时从头接收。
        let mut offset = if progress.offset > size { 0 } else { progress.offset };
        while offset < size {
            let bytes = self
                .life(from, Request::Original { digest: digest.clone(), offset })
                .await?;
            if bytes.is_empty() || bytes.len() > block || offset + bytes.len() as u64 > size {
                return Err(invalid());
            }
            let data = STANDARD.encode(&bytes);
            self.life(to, Request::Stage { digest: digest.clone(), offset, data })
                .await?;
            offset += bytes.len() as u64;
        }
        Ok(())
    }

    async fn copyRecord(
        &self,
        from: Side,
        id: &str,
        source: &Head,
        target: Option<&Head>,
    ) -> Result<(), TurnError> {
        let record: Record = self
            .lifeReply(
                from,
                Request::Record {
                    id: id.to_owned(),
                    revision: source.revision.clone(),
                },
            )
            .await?;
        if let Some(asset) = &record.entry.asset {
            self.copyOriginal(from, &asset.digest, asset.size).await?;
        }
        self.life(
            opposite(from),
            Request::Store {
                id: id.to_owned(),
                expected: target.map(|head| head.revision.clone()),
                record: Box::new(record),
            },
        )
        .await?;
        Ok(())
    }

    async fn copyLife(
        &self,
        from: Side,
        id: &str,
        source: &Head,
        target: Option<&Head>,
        exchange: Exchange,
    ) -> Result<(), TurnError> {
        let sources = match exchange {
            Exchange::Records if !source.deleted => {
                return self.copyRecord(from, id, source, target).await;
            }
            Exchange::Packets { sources } => sources,
            Exchange::Records => false,
        };
        let destination = opposite(from);
        let write = if source.deleted {
            let target = target.ok_or_else(invalid)?;
            Request::Remove {
                id: id.to_owned(),
                expected: target.revision.clone(),
                revision: source.revision.clone(),
            }
        } else {
            let packet = self
                .life(
                    from,
                    Request::Read {
                        id: id.to_owned(),
                        revision: source.revision.clone(),
                        sources: sources.then_some(true),
                    },
                )
                .await?;
            if packet.len() > 24 * 1024 * 1024 {
                return Err(invalid());
            }
            for (index, bytes) in packet.chunks(chunk).enumerate() {
                if !self.sharing() {
                    return Err(invalid());
                }
                self.send(
                    destination,
                    Command::Block {
                        offset: index * chunk,
                        data: STANDARD.encode(bytes),
                        file: false,
                        life: true,
                    },
                )
                .await?;
            }
            Request::Apply {
                id: id.to_owned(),
                expected: target.map(|head| head.revision.clone()),
                digest: digest(&packet),
            }
        };
        self.life(destination, write).await?;
        Ok(())
    }

    /// 返回是否已对齐。来源缺少原件时跳过，留待以后补齐。
    async fn lifePair(
        &self,
        id: &str,
        phone: Option<&Head>,
        desktop: Option<&Head>,
        exchange: Exchange,
    ) -> Result<bool, TurnError> {
        let revision = match (phone, desktop) {
            (Some(p), Some(d)) if p.revision == d.revision && p.deleted == d.deleted => {
                if p.missing {
                    self.copyLife(Side::Desktop, id, d, Some(p), exchange).await?;
                } else if d.missing {
                    self.copyLife(Side::Phone, id, p, Some(d), exchange).await?;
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
                self.copyLife(from, id, source, Some(target), exchange).await?;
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
                    self.life(
                        Side::Phone,
                        Request::Preserve {
                            id: id.to_owned(),
                            revision: p.revision.clone(),
                            other: d.revision.clone(),
                        },
                    )
                    .await?;
                }
                self.copyLife(from, id, source, Some(target), exchange).await?;
                &source.revision
            }
            (Some(p), None) if !p.deleted => {
                self.copyLife(Side::Phone, id, p, None, exchange).await?;
                &p.revision
            }
            (None, Some(d)) if !d.deleted => {
                self.copyLife(Side::Desktop, id, d, None, exchange).await?;
                &d.revision
            }
            _ => return Ok(true),
        };
        for side in [Side::Desktop, Side::Phone] {
            self.life(
                side,
                Request::Confirm {
                    id: id.to_owned(),
                    revision: revision.clone(),
                },
            )
            .await?;
        }
        Ok(true)
    }

    /// 配置与规则交给云同步合并器，它要访问对端时经这里走同一条签名通道。
    async fn lifeRules(&self, offer: &direct::Offer) -> Result<(), TurnError> {
        let host = self.rules.as_ref().ok_or_else(invalid)?;
        let (sender, mut calls) = tokio::sync::mpsc::channel::<direct::Call>(1);
        let merge = direct::synchronize(host, &self.peer, offer, sender);
        tokio::pin!(merge);
        loop {
            tokio::select! {
                biased;
                result = &mut merge => return result,
                Some((request, reply)) = calls.recv() => {
                    let result = self.lifeReply(Side::Desktop, Request::Config { request }).await;
                    let _ = reply.send(result);
                }
            }
        }
    }

    /// 两端都没有新变化时只交换一次进度。
    /// `confirm` 用于本人点了立即同步，没有变化也向两端登记本次核对的时间。
    pub(super) async fn syncLife(&self, confirm: bool) -> Result<(), TurnError> {
        if !self.sharing() {
            return Err(TurnError::bad("请先在本机开启设备直连"));
        }
        let closed = || TurnError::busy("请在电脑的「生活 → 设备直连」开启这台手机");
        let desktop: Option<direct::Standing> =
            match self.lifeReply(Side::Desktop, Request::Probe).await {
                Ok(standing) => standing,
                // 旧版电脑不报告进度，每次触发都要核对索引。
                Err(error) if unsupported(&error) => {
                    let older = self.olderIndexes().await?.ok_or_else(closed)?;
                    return self.exchangeRecords(older).await.map(|_| ());
                }
                Err(error) => return Err(error),
            };
        let desktop = desktop.ok_or_else(closed)?;
        let phone: Option<direct::Standing> = self.lifeReply(Side::Phone, Request::Probe).await?;
        let phone = phone.ok_or_else(invalid)?;
        let recheck = confirm && (phone.missing || desktop.missing);
        if phone.aligned(&desktop) && !recheck {
            if confirm {
                self.finishLife(phone.stamp, desktop.stamp, None).await?;
            }
            return Ok(());
        }
        // 应用对端内容可能在另一端引出新的变化，核对到两端都没有变化为止。
        for _ in 0..8 {
            let desktop: Option<Snapshot> = self.lifeReply(Side::Desktop, Request::Index).await?;
            let phone: Option<Snapshot> = self.lifeReply(Side::Phone, Request::Index).await?;
            let (phone, desktop) = (phone.ok_or_else(closed)?, desktop.ok_or_else(closed)?);
            let missing = self
                .exchangeRecords(Indexes {
                    phone: phone.records,
                    desktop: desktop.records,
                    exchange: Exchange::Records,
                })
                .await?;
            self.lifeRules(&desktop.offer).await?;
            let preferences = phone.offer.preferences() && desktop.offer.preferences();
            let round = Some(Round { missing, preferences });
            if self.finishLife(phone.stamp, desktop.stamp, round).await? {
                return Ok(());
            }
        }
        Err(TurnError::busy("两端内容仍在变化，稍后继续同步"))
    }

    /// 登记两端取索引时的序号，返回此后是否都没有新变化。
    async fn finishLife(
        &self,
        phone: i64,
        desktop: i64,
        round: Option<Round>,
    ) -> Result<bool, TurnError> {
        let there: direct::Standing = self
            .lifeReply(
                Side::Desktop,
                Request::Finish { stamp: desktop, other: phone, round },
            )
            .await?;
        let here: direct::Standing = self
            .lifeReply(
                Side::Phone,
                Request::Finish { stamp: phone, other: desktop, round },
            )
            .await?;
        Ok(here.aligned(&there))
    }

    /// 旧电脑在解析未知 action 时即返回固定的 400，尚未读取索引。
    /// 仅此时改用更早的请求，仍须取得已签名通道上的有效响应。
    async fn olderIndexes(&self) -> Result<Option<Indexes>, TurnError> {
        let older: [fn() -> Request; 5] = [
            || Request::SourceIndex,
            || Request::TransferIndex,
            || Request::ReceiptIndex,
            || Request::WalletIndex,
            || Request::LegacyIndex,
        ];
        for (step, request) in older.into_iter().enumerate() {
            let desktop: Option<Index> = match self.lifeReply(Side::Desktop, request()).await {
                Ok(index) => index,
                Err(error) if unsupported(&error) => continue,
                Err(error) => return Err(error),
            };
            let phone: Option<Index> = self.lifeReply(Side::Phone, request()).await?;
            // 旧端严格拒绝未知字段，只有第五版才交换账单正文来源与主账修订。
            let exchange = Exchange::Packets { sources: step == 0 };
            return Ok(phone
                .zip(desktop)
                .map(|(phone, desktop)| Indexes { phone, desktop, exchange }));
        }
        Err(invalid())
    }

    /// 返回仍缺少原件的记录数。
    async fn exchangeRecords(&self, indexes: Indexes) -> Result<i64, TurnError> {
        let Indexes { phone, desktop, exchange } = indexes;
        let ids = phone.keys().chain(desktop.keys()).collect::<BTreeSet<_>>();
        let mut missing = 0;
        for id in ids {
            let p = phone.get(id);
            let d = desktop.get(id);
            if p.is_some_and(Head::needsUpgrade) || d.is_some_and(Head::needsUpgrade) {
                continue;
            }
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
            if !self.lifePair(id, p, d, exchange).await? {
                missing += 1;
            }
        }
        Ok(missing)
    }
}
