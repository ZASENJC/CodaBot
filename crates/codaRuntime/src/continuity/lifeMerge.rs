//! 手机协调生活记录的双向交换。每次写入只接受刚才读到的版本，缺项不能表示删除。
use super::{Command, Pair, Side, TurnError, chunk, digest, invalid};
use crate::life::sync::{Head, Index, Request};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::BTreeSet;

impl Pair<'_> {
    fn sharing(&self) -> bool {
        crate::life::sync::allowed(self.host.dataDir(), &self.peer)
    }

    async fn life(&self, side: Side, request: Request) -> Result<Vec<u8>, TurnError> {
        if !self.sharing() {
            return Err(invalid());
        }
        self.send(side, Command::Life { request }).await
    }

    async fn lifeIndex(&self, side: Side) -> Result<Option<Index>, TurnError> {
        let response = self.life(side, Request::Index).await?;
        serde_json::from_slice(&response).map_err(|_| invalid())
    }

    async fn copyLife(
        &self,
        from: Side,
        id: &str,
        source: &Head,
        target: Option<&Head>,
    ) -> Result<(), TurnError> {
        let destination = match from {
            Side::Phone => Side::Desktop,
            Side::Desktop => Side::Phone,
        };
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

    async fn lifePair(
        &self,
        id: &str,
        phone: Option<&Head>,
        desktop: Option<&Head>,
    ) -> Result<bool, TurnError> {
        let mut conflict = false;
        let revision = match (phone, desktop) {
            (Some(p), Some(d)) if p.revision == d.revision && p.deleted == d.deleted => {
                if p.missing {
                    self.copyLife(Side::Desktop, id, d, Some(p)).await?;
                } else if d.missing {
                    self.copyLife(Side::Phone, id, p, Some(d)).await?;
                }
                &p.revision
            }
            (Some(p), Some(d)) if p.deleted && d.deleted => return Ok(false),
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
                    conflict = true;
                }
                let usePhone = if phoneChanged && desktopChanged {
                    d.deleted
                } else {
                    phoneChanged
                };
                if usePhone {
                    self.copyLife(Side::Phone, id, p, Some(d)).await?;
                    &p.revision
                } else {
                    self.copyLife(Side::Desktop, id, d, Some(p)).await?;
                    &d.revision
                }
            }
            (Some(p), None) if !p.deleted => {
                self.copyLife(Side::Phone, id, p, None).await?;
                &p.revision
            }
            (None, Some(d)) if !d.deleted => {
                self.copyLife(Side::Desktop, id, d, None).await?;
                &d.revision
            }
            _ => return Ok(false),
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
        Ok(conflict)
    }

    pub(super) async fn syncLife(&self) -> Result<Option<String>, TurnError> {
        if !self.sharing() {
            return Ok(None);
        }
        let Some(phone) = self.lifeIndex(Side::Phone).await? else {
            return Ok(None);
        };
        let Some(desktop) = self.lifeIndex(Side::Desktop).await? else {
            return Ok(Some("生活同步待电脑开启".into()));
        };
        let ids = phone.keys().chain(desktop.keys()).collect::<BTreeSet<_>>();
        let mut conflicts = 0;
        let mut changes = 0;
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
            // ACT: 生活记录与前台对话共用通道，每轮最多交换 32 条；余下条目在后续同步继续。
            if changes == 32 {
                return Ok(Some("生活记录分批同步中".into()));
            }
            match self.lifePair(id, p, d).await {
                Ok(true) => conflicts += 1,
                Ok(false) => (),
                Err(_) if p.is_some_and(|r| r.missing) || d.is_some_and(|r| r.missing) => {
                    self.link.verify().await?;
                    if !self.sharing() {
                        return Ok(None);
                    }
                    missing += 1;
                    continue;
                }
                Err(error) => return Err(error),
            }
            changes += 1;
        }
        Ok(Some(if missing > 0 {
            format!("生活有 {missing} 条记录缺少原件")
        } else if conflicts > 0 {
            format!("生活保留 {conflicts} 个冲突副本，待同步")
        } else {
            "生活已同步".to_owned()
        }))
    }
}
