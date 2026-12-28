//! 出来事の「原因」を結果まで引き継ぐ番号。
//!
//! 発話・コメント・報酬などが入った時点で [`next`] で1つ割り当て、Flowgraph の実行と
//! AI の応答を [`scope`] の中で動かす。その間に作られた `ChannelDatum` / `ControlEvent` は
//! [`current`] から同じ番号を得るため、画面は時刻から推測せずに原因と結果を結べる。
//!
//! `tokio::spawn` した先へは引き継がれない。Flowgraph の遅延・再開は `TriggerHandle` が番号を運ぶ。

use std::future::Future;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

tokio::task_local! {
	static CURRENT: Option<u64>;
}

/// 新しい番号。再起動をまたいでも重ならず、JavaScript の整数でも正確に表せる範囲に収める。
pub fn next() -> u64 {
	static COUNTER: OnceLock<AtomicU64> = OnceLock::new();
	COUNTER
		.get_or_init(|| {
			let ms = std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map_or(0, |elapsed| elapsed.as_millis() as u64);
			AtomicU64::new(ms * 1000)
		})
		.fetch_add(1, Ordering::Relaxed)
}

/// いま処理中の出来事の番号。原因の分からない処理では `None`。
pub fn current() -> Option<u64> {
	CURRENT.try_with(|cause| *cause).ok().flatten()
}

pub async fn scope<F: Future>(cause: Option<u64>, future: F) -> F::Output {
	CURRENT.scope(cause, future).await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn cause_is_visible_only_inside_its_scope() {
		assert_eq!(current(), None);
		let (a, b) = (next(), next());
		assert_ne!(a, b);
		assert!(b < 1 << 53, "must stay exact in JavaScript");
		scope(Some(a), async {
			assert_eq!(current(), Some(a));
			tokio::task::yield_now().await;
			scope(Some(b), async { assert_eq!(current(), Some(b)) }).await;
			scope(None, async { assert_eq!(current(), None) }).await;
			assert_eq!(current(), Some(a));
		})
		.await;
		assert_eq!(current(), None);
	}
}
