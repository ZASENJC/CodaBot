//! 生活数据在本机提交前复核登录身份。这里不发起网络请求，也不接触令牌。
use super::{DesktopAccountAuthority, DesktopAccountSnapshot, Ordering, snapshotFromAccount};

impl DesktopAccountAuthority {
    /// 本机短事务在回填前复核。账号锁被登录、退出或令牌轮换占用时让本轮暂停。
    pub fn lifeSessionCurrent(&self, expected: &DesktopAccountSnapshot) -> bool {
        let Ok(inner) = self.stateLock.try_lock() else {
            return false;
        };
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        self.signingOutCount.load(Ordering::SeqCst) == 0
            && !inner.refreshBlockedIssuers.contains(&self.issuer)
            && inner
                .loaded
                .as_ref()
                .and_then(|s| s.account.as_ref())
                .is_some_and(|account| {
                    snapshotFromAccount(&self.issuer, account, epoch) == *expected
                })
    }
}
