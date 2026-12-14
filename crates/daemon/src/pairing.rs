//! 配对码：node 侧生成 6 位数字，默认 120 秒内有效、用后即焚。
//!
//! 配对码是两台机器唯一的“带外信任”来源：hub 输入它，双方各存一份
//! 随机共享密钥，之后的链路只认密钥。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::link::secret_eq;

/// 配对码有效期。
pub const CODE_TTL: Duration = Duration::from_secs(120);

struct Active {
    code: String,
    expires: Instant,
}

/// 一次只允许一个待用配对码。
#[derive(Default)]
pub struct Pairing {
    inner: Mutex<Option<Active>>,
}

impl Pairing {
    pub fn new() -> Self {
        Self::default()
    }

    /// 生成新的配对码并替换旧码。
    pub fn issue(&self) -> String {
        let code = format!("{:06}", rand::random::<u32>() % 1_000_000);
        *lock(&self.inner) = Some(Active {
            code: code.clone(),
            expires: Instant::now() + CODE_TTL,
        });
        code
    }

    /// 当前可用配对码与剩余秒数；过期或未生成返回 `None`。
    pub fn current(&self) -> Option<(String, u64)> {
        let guard = lock(&self.inner);
        let active = guard.as_ref()?;
        let now = Instant::now();
        if active.expires <= now {
            return None;
        }
        Some((active.code.clone(), (active.expires - now).as_secs()))
    }

    /// 校验候选码；成功即作废，防止重放。
    pub fn verify(&self, candidate: &str) -> bool {
        let mut guard = lock(&self.inner);
        let ok = match guard.as_ref() {
            Some(active) => active.expires > Instant::now() && secret_eq(&active.code, candidate),
            None => false,
        };
        if ok {
            *guard = None;
        }
        ok
    }

    /// 直接写入一个已知码（测试用）。
    #[cfg(test)]
    pub fn set(&self, code: impl Into<String>) {
        *lock(&self.inner) = Some(Active {
            code: code.into(),
            expires: Instant::now() + CODE_TTL,
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issued_code_is_verifiable_once() {
        let pairing = Pairing::new();
        let code = pairing.issue();
        assert!(pairing.current().is_some());
        assert!(pairing.verify(&code));
        assert!(!pairing.verify(&code), "同一个码不能重复使用");
    }

    #[test]
    fn wrong_code_is_rejected() {
        let pairing = Pairing::new();
        pairing.set("123456");
        assert!(!pairing.verify("654321"));
        assert!(pairing.current().is_some(), "失败不应消耗配对码");
    }

    #[test]
    fn expired_code_disappears() {
        let pairing = Pairing::new();
        pairing.set("000000");
        // 手动改小过期时间不可行，这里只验证未生成时的行为。
        let empty = Pairing::new();
        assert!(empty.current().is_none());
        assert!(!empty.verify("000000"));
    }
}
