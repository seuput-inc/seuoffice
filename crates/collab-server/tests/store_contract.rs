//! The memory store keeps the store contract; a clone is a second instance
//! over the same data, as another process would open a shared database.

use collab_server::MemoryStore;
use collab_server::store_contract::{Options, Outcome, run};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_memory_store_keeps_the_store_contract() {
    let store = MemoryStore::new();
    let reports = run(
        || store.clone(),
        Options {
            reopen: Some(Box::new(|store: &MemoryStore| store.clone())),
            concurrency: 32,
        },
    )
    .await;
    assert_eq!(reports.len(), 15);
    for report in &reports {
        assert_eq!(report.outcome, Outcome::Passed, "{}", report.name);
    }
}

#[tokio::test]
async fn a_case_that_needs_a_second_instance_is_skipped_without_one() {
    let reports = run(MemoryStore::new, Options::default()).await;
    let skipped: Vec<_> = reports
        .iter()
        .filter(|report| matches!(report.outcome, Outcome::Skipped(_)))
        .collect();
    assert_eq!(skipped.len(), 1);
}

/// A store that forgets the duplicate check fails the contract, so the
/// contract catches what it claims to
#[tokio::test]
async fn a_store_that_appends_a_repeated_submit_fails() {
    use collab_server::store::StoreError;
    use collab_server::{
        AppendRequest, AppendResult, Change, CollabStore, Created, EpochHead, NewEpoch,
    };

    #[derive(Clone, Default)]
    struct Forgetful(MemoryStore);

    impl CollabStore for Forgetful {
        async fn load(&self, d: &str) -> Result<Option<EpochHead>, StoreError> {
            self.0.load(d).await
        }
        async fn create(&self, d: &str, e: NewEpoch) -> Result<Created, StoreError> {
            self.0.create(d, e).await
        }
        async fn read_base(&self, d: &str, e: &str) -> Result<bytes::Bytes, StoreError> {
            self.0.read_base(d, e).await
        }
        async fn append(
            &self,
            d: &str,
            e: &str,
            c: &AppendRequest,
        ) -> Result<AppendResult, StoreError> {
            // a fresh seq each time: the repeat is never recognised
            let mut fresh = c.clone();
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 40);
            fresh.seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0.append(d, e, &fresh).await
        }
        async fn read(
            &self,
            d: &str,
            e: &str,
            after: u64,
            limit: u64,
        ) -> Result<Vec<Change>, StoreError> {
            self.0.read(d, e, after, limit).await
        }
        async fn mark_saved(&self, d: &str, e: &str, v: u64) -> Result<u64, StoreError> {
            self.0.mark_saved(d, e, v).await
        }
        async fn drop_epoch(&self, d: &str, e: &str) -> Result<(), StoreError> {
            self.0.drop_epoch(d, e).await
        }
    }

    let reports = run(Forgetful::default, Options::default()).await;
    let failed = reports
        .iter()
        .find(|report| {
            report
                .name
                .starts_with("a repeated (client, seq) is a duplicate")
        })
        .unwrap();
    assert!(matches!(failed.outcome, Outcome::Failed(_)), "{failed:?}");
}
