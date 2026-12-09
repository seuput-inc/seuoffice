//! Checks that a [`CollabStore`] keeps the contract the server's ordering
//! guarantee rests on, as `storeContract` of `@seuoffice/collab/conformance`
//! does for a JavaScript store. Each case makes its own documents under fresh
//! ids, so a store backed by one shared database can run every case.
//!
//! The race cases call the store from several tasks at once. Passing them
//! does not prove atomicity: the database must compare and append in one
//! conditional write.

use std::sync::Arc;

use futures_util::future::join_all;

use crate::json::{JsString, Json};
use crate::model::Format;
use crate::store::{AppendRequest, AppendResult, CollabStore, Created, EpochHead, NewEpoch};

/// How one case went
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed(String),
    /// why the case could not run against this store
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReport {
    pub name: String,
    pub outcome: Outcome,
}

/// Opens a second instance over the data of the first
pub type Reopen<S> = Box<dyn Fn(&S) -> S + Send + Sync>;

/// Options of [`run`]
pub struct Options<S> {
    /// A second store instance over the same backing data, as another server
    /// process would open it. Leave it out for a store that lives in one
    /// process; that case is skipped.
    pub reopen: Option<Reopen<S>>,
    /// concurrent calls in the race cases
    pub concurrency: usize,
}

impl<S> Default for Options<S> {
    fn default() -> Self {
        Options {
            reopen: None,
            concurrency: 16,
        }
    }
}

type Checked = Result<(), String>;

fn check(ok: bool, message: impl FnOnce() -> String) -> Checked {
    if ok { Ok(()) } else { Err(message()) }
}

fn format() -> Format {
    Format {
        name: "store-contract".into(),
        schema: 1,
    }
}

const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", jscompat::random_uuid())
}

fn base(size: usize) -> bytes::Bytes {
    (0..size)
        .map(|i| ((i * 31 + 7) & 0xff) as u8)
        .collect::<Vec<u8>>()
        .into()
}

fn change(base: u64, client: &str, seq: u64) -> AppendRequest {
    AppendRequest {
        base,
        client: client.into(),
        seq,
        author: format!("author of {client}"),
        ops: Arc::from(vec![Json::from(format!("{client}.{seq}"))]),
    }
}

/// JSON equality that ignores key order: many databases reorder keys
pub fn same_json(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
        }
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.iter()
                        .find(|(other, _)| other == key)
                        .is_some_and(|(_, other)| same_json(value, other))
                })
        }
        _ => a == b,
    }
}

fn store_error(what: &str) -> impl FnOnce(crate::store::StoreError) -> String + '_ {
    move |error| format!("{what}: the store failed: {error}")
}

/// a document with a fresh epoch on `store`
async fn opened<S: CollabStore>(store: &S) -> Result<(String, String), String> {
    let document = unique("doc");
    let epoch = unique("epoch");
    let created = store
        .create(
            &document,
            NewEpoch {
                id: epoch.clone(),
                format: format(),
                base_hash: HASH.into(),
                base: base(64),
            },
        )
        .await
        .map_err(store_error("create"))?;
    check(created == Created::Created, || {
        format!("create on a new document: expected Created, got {created:?}")
    })?;
    Ok((document, epoch))
}

async fn append<S: CollabStore>(
    store: &S,
    document: &str,
    epoch: &str,
    request: &AppendRequest,
) -> Result<AppendResult, String> {
    store
        .append(document, epoch, request)
        .await
        .map_err(store_error("append"))
}

async fn expect<S: CollabStore>(
    store: &S,
    document: &str,
    epoch: &str,
    request: &AppendRequest,
    expected: AppendResult,
    what: &str,
) -> Checked {
    let got = append(store, document, epoch, request).await?;
    check(got == expected, || {
        format!("{what}: expected {expected:?}, got {got:?}")
    })
}

async fn head<S: CollabStore>(store: &S, document: &str) -> Result<Option<EpochHead>, String> {
    store.load(document).await.map_err(store_error("load"))
}

/// Run every case against stores `make` gives (a new instance or the same one each time).
pub async fn run<S, M>(make: M, options: Options<S>) -> Vec<CaseReport>
where
    S: CollabStore + Clone,
    M: Fn() -> S,
{
    let n = options.concurrency.max(2);
    let mut reports = Vec::new();
    let mut record = |name: &str, outcome: Checked| {
        reports.push(CaseReport {
            name: name.to_owned(),
            outcome: match outcome {
                Ok(()) => Outcome::Passed,
                Err(message) => Outcome::Failed(message),
            },
        });
    };

    record(
        "load finds nothing on a new document, then the head of the epoch create made",
        async {
            let store = make();
            let document = unique("doc");
            check(head(&store, &document).await?.is_none(), || {
                "load on a new document: expected none".into()
            })?;
            store
                .create(
                    &document,
                    NewEpoch {
                        id: "e1".into(),
                        format: format(),
                        base_hash: HASH.into(),
                        base: base(8),
                    },
                )
                .await
                .map_err(store_error("create"))?;
            let loaded = head(&store, &document).await?;
            let expected = EpochHead {
                id: "e1".into(),
                format: format(),
                base_hash: HASH.into(),
                head: 0,
                saved: 0,
            };
            check(loaded.as_ref() == Some(&expected), || {
                format!("load after create: expected {expected:?}, got {loaded:?}")
            })
        }
        .await,
    );

    record(
        "create is first-wins: created, then exists, and the first epoch stays",
        async {
            let store = make();
            let (document, epoch) = opened(&store).await?;
            let again = store
                .create(
                    &document,
                    NewEpoch {
                        id: unique("other"),
                        format: Format {
                            name: "other".into(),
                            schema: 9,
                        },
                        base_hash: "b".repeat(64),
                        base: base(4),
                    },
                )
                .await
                .map_err(store_error("create"))?;
            check(again == Created::Exists, || {
                format!("a second create: expected Exists, got {again:?}")
            })?;
            let loaded = head(&store, &document).await?;
            check(
                loaded
                    .as_ref()
                    .is_some_and(|h| h.id == epoch && h.format == format()),
                || format!("after a second create: expected the first epoch, got {loaded:?}"),
            )
        }
        .await,
    );

    record(
        &format!("create is first-wins under {n} concurrent creates"),
        async {
            let store = make();
            let document = unique("doc");
            let ids: Vec<String> = (0..n).map(|i| format!("epoch-{i}")).collect();
            let tasks = ids.iter().map(|id| {
                let (store, document, id) = (store.clone(), document.clone(), id.clone());
                tokio::spawn(async move {
                    let epoch = NewEpoch {
                        id,
                        format: format(),
                        base_hash: HASH.into(),
                        base: base(8),
                    };
                    store
                        .create(&document, epoch)
                        .await
                        .map_err(|e| e.to_string())
                })
            });
            let results = join_all(tasks).await;
            let mut winners = Vec::new();
            for (id, result) in ids.iter().zip(results) {
                match result.map_err(|e| e.to_string())? {
                    Ok(Created::Created) => winners.push(id.clone()),
                    Ok(Created::Exists) => {}
                    Err(error) => return Err(format!("create failed: {error}")),
                }
            }
            check(winners.len() == 1, || {
                format!("expected exactly one Created, got {}", winners.len())
            })?;
            let loaded = head(&store, &document).await?;
            check(loaded.as_ref().is_some_and(|h| h.id == winners[0]), || {
                format!(
                    "load after the race: expected {}, got {loaded:?}",
                    winners[0]
                )
            })
        }
        .await,
    );

    record(
        "readBase returns exactly the bytes given to create",
        async {
            let store = make();
            let document = unique("doc");
            let bytes = base(300_000);
            store
                .create(
                    &document,
                    NewEpoch {
                        id: "e".into(),
                        format: format(),
                        base_hash: HASH.into(),
                        base: bytes.clone(),
                    },
                )
                .await
                .map_err(store_error("create"))?;
            let read = store
                .read_base(&document, "e")
                .await
                .map_err(store_error("readBase"))?;
            check(read == bytes, || "readBase: the bytes differ".into())
        }
        .await,
    );

    record(
        "append appends only at the head, and answers stale with the head otherwise",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "first",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 2),
                AppendResult::Stale { head: 1 },
                "behind",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(5, "a", 2),
                AppendResult::Stale { head: 1 },
                "ahead",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(1, "a", 2),
                AppendResult::Appended { v: 2 },
                "at the head",
            )
            .await?;
            let loaded = head(&store, &d).await?;
            check(loaded.as_ref().is_some_and(|h| h.head == 2), || {
                format!("head after two appends: got {loaded:?}")
            })
        }
        .await,
    );

    record(
        "a repeated (client, seq) is a duplicate with its first version, whatever its base",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "first",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(1, "b", 1),
                AppendResult::Appended { v: 2 },
                "other client",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(2, "a", 1),
                AppendResult::Duplicate { v: 1 },
                "at the head",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 1),
                AppendResult::Duplicate { v: 1 },
                "at its base",
            )
            .await?;
            expect(
                &store,
                &d,
                &e,
                &change(7, "a", 1),
                AppendResult::Duplicate { v: 1 },
                "ahead",
            )
            .await
        }
        .await,
    );

    record(
        "append answers gone for an unknown document, another epoch, and a dropped epoch",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            expect(
                &store,
                &unique("doc"),
                &e,
                &change(0, "a", 1),
                AppendResult::Gone,
                "unknown document",
            )
            .await?;
            expect(
                &store,
                &d,
                "another",
                &change(0, "a", 1),
                AppendResult::Gone,
                "another epoch",
            )
            .await?;
            store
                .drop_epoch(&d, &e)
                .await
                .map_err(store_error("drop"))?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 1),
                AppendResult::Gone,
                "dropped epoch",
            )
            .await?;
            check(store.read_base(&d, &e).await.is_err(), || {
                "readBase of a dropped epoch: expected a failure".into()
            })?;
            check(store.read(&d, &e, 0, 10).await.is_err(), || {
                "read of a dropped epoch: expected a failure".into()
            })
        }
        .await,
    );

    record(
        &format!("{n} concurrent appends at one base: one appended, the rest stale"),
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            let tasks = (0..n).map(|i| {
                let (store, d, e) = (store.clone(), d.clone(), e.clone());
                tokio::spawn(async move {
                    store
                        .append(&d, &e, &change(0, &format!("client-{i}"), 1))
                        .await
                        .map_err(|e| e.to_string())
                })
            });
            let mut appended = 0;
            for result in join_all(tasks).await {
                match result.map_err(|e| e.to_string())?? {
                    AppendResult::Appended { v: 1 } => appended += 1,
                    AppendResult::Stale { head: 1 } => {}
                    other => return Err(format!("expected appended or stale at 1, got {other:?}")),
                }
            }
            check(appended == 1, || {
                format!("expected one appended, got {appended}")
            })
        }
        .await,
    );

    record(
        &format!("{n} concurrent copies of one submit: one appended, the rest duplicate"),
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            let tasks = (0..n).map(|_| {
                let (store, d, e) = (store.clone(), d.clone(), e.clone());
                tokio::spawn(async move {
                    store
                        .append(&d, &e, &change(0, "same", 1))
                        .await
                        .map_err(|e| e.to_string())
                })
            });
            let mut appended = 0;
            for result in join_all(tasks).await {
                match result.map_err(|e| e.to_string())?? {
                    AppendResult::Appended { v: 1 } => appended += 1,
                    AppendResult::Duplicate { v: 1 } => {}
                    other => {
                        return Err(format!(
                            "expected appended or duplicate at 1, got {other:?}"
                        ));
                    }
                }
            }
            check(appended == 1, || {
                format!("expected one appended, got {appended}")
            })
        }
        .await,
    );

    record(
        "read is ordered, gapless, honours its limit and returns what was appended",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            for v in 1..=5 {
                expect(
                    &store,
                    &d,
                    &e,
                    &change(v - 1, "a", v),
                    AppendResult::Appended { v },
                    "append",
                )
                .await?;
            }
            let all = store
                .read(&d, &e, 0, 10)
                .await
                .map_err(store_error("read"))?;
            check(all.len() == 5, || {
                format!("read(0, 10): expected 5 changes, got {}", all.len())
            })?;
            for (i, got) in all.iter().enumerate() {
                let v = i as u64 + 1;
                let sent = change(v - 1, "a", v);
                check(
                    got.v == v
                        && got.client == sent.client
                        && got.seq == v
                        && got.author == sent.author
                        && got.ops.len() == sent.ops.len()
                        && got
                            .ops
                            .iter()
                            .zip(sent.ops.iter())
                            .all(|(a, b)| same_json(a, b)),
                    || format!("read(0, 10)[{i}]: got {got:?}"),
                )?;
            }
            let page = store
                .read(&d, &e, 2, 2)
                .await
                .map_err(store_error("read"))?;
            check(
                page.iter().map(|c| c.v).collect::<Vec<_>>() == [3, 4],
                || format!("read(2, 2): expected versions 3 and 4, got {page:?}"),
            )?;
            let past = store
                .read(&d, &e, 5, 10)
                .await
                .map_err(store_error("read"))?;
            check(past.is_empty(), || {
                format!("read(5, 10): expected nothing, got {past:?}")
            })
        }
        .await,
    );

    record(
        "an op of several hundred KiB comes back from read exactly as appended",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            let big: String = (0..300 * 1024)
                .map(|i| char::from(b'a' + (i % 26) as u8))
                .collect();
            let op = Json::Object(vec![
                (JsString::from("text"), Json::from(big)),
                (JsString::from("n"), Json::Number(-2.5)),
                (JsString::from("e"), Json::Number(1e21)),
            ]);
            let mut request = change(0, "big", 1);
            request.ops = Arc::from(vec![op.clone()]);
            expect(
                &store,
                &d,
                &e,
                &request,
                AppendResult::Appended { v: 1 },
                "append",
            )
            .await?;
            let read = store
                .read(&d, &e, 0, 1)
                .await
                .map_err(store_error("read"))?;
            check(
                read.len() == 1 && read[0].ops.len() == 1 && same_json(&read[0].ops[0], &op),
                || "the large op came back changed".into(),
            )
        }
        .await,
    );

    record(
        "markSaved returns the highest version reported and never moves back",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            for v in 1..=3 {
                expect(
                    &store,
                    &d,
                    &e,
                    &change(v - 1, "a", v),
                    AppendResult::Appended { v },
                    "append",
                )
                .await?;
            }
            let first = store
                .mark_saved(&d, &e, 2)
                .await
                .map_err(store_error("markSaved"))?;
            check(first == 2, || {
                format!("markSaved(2): expected 2, got {first}")
            })?;
            let back = store
                .mark_saved(&d, &e, 1)
                .await
                .map_err(store_error("markSaved"))?;
            check(back == 2, || {
                format!("markSaved(1) after 2: expected 2, got {back}")
            })?;
            let loaded = head(&store, &d).await?;
            check(
                loaded.as_ref().is_some_and(|h| h.saved == 2 && h.head == 3),
                || format!("load after markSaved: got {loaded:?}"),
            )
        }
        .await,
    );

    record(
        "drop ends the epoch it names; a later create starts again at version 0",
        async {
            let store = make();
            let (d, e) = opened(&store).await?;
            expect(
                &store,
                &d,
                &e,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "append",
            )
            .await?;
            store
                .drop_epoch(&d, "another")
                .await
                .map_err(store_error("drop"))?;
            let kept = head(&store, &d).await?;
            check(kept.as_ref().is_some_and(|h| h.id == e), || {
                format!("dropping another epoch removed this one: got {kept:?}")
            })?;
            store
                .drop_epoch(&d, &e)
                .await
                .map_err(store_error("drop"))?;
            check(head(&store, &d).await?.is_none(), || {
                "load after drop: expected none".into()
            })?;
            let next = unique("epoch");
            let created = store
                .create(
                    &d,
                    NewEpoch {
                        id: next.clone(),
                        format: format(),
                        base_hash: HASH.into(),
                        base: base(8),
                    },
                )
                .await
                .map_err(store_error("create"))?;
            check(created == Created::Created, || {
                format!("create after drop: got {created:?}")
            })?;
            let loaded = head(&store, &d).await?;
            check(
                loaded
                    .as_ref()
                    .is_some_and(|h| h.id == next && h.head == 0 && h.saved == 0),
                || format!("the new epoch: got {loaded:?}"),
            )?;
            expect(
                &store,
                &d,
                &next,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "a dropped epoch's seq",
            )
            .await
        }
        .await,
    );

    record(
        "documents do not share epochs, logs or seqs",
        async {
            let store = make();
            let (d1, e1) = opened(&store).await?;
            let (d2, e2) = opened(&store).await?;
            expect(
                &store,
                &d1,
                &e1,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "first document",
            )
            .await?;
            expect(
                &store,
                &d2,
                &e2,
                &change(0, "a", 1),
                AppendResult::Appended { v: 1 },
                "second document",
            )
            .await?;
            expect(
                &store,
                &d2,
                &e1,
                &change(1, "a", 2),
                AppendResult::Gone,
                "the other document's epoch",
            )
            .await?;
            let first = head(&store, &d1).await?;
            let second = head(&store, &d2).await?;
            check(
                first.as_ref().is_some_and(|h| h.id == e1 && h.head == 1)
                    && second.as_ref().is_some_and(|h| h.id == e2 && h.head == 1),
                || format!("heads: got {first:?} and {second:?}"),
            )
        }
        .await,
    );

    let name = "a second instance over the same data sees the same epoch and shares its guarantees";
    match &options.reopen {
        None => reports.push(CaseReport {
            name: name.into(),
            outcome: Outcome::Skipped(
                "no reopen given: run it when the store serves several server processes".into(),
            ),
        }),
        Some(reopen) => {
            let outcome = async {
                let one = make();
                let two = reopen(&one);
                let (d, e) = opened(&one).await?;
                expect(
                    &two,
                    &d,
                    &e,
                    &change(0, "a", 1),
                    AppendResult::Appended { v: 1 },
                    "through the second",
                )
                .await?;
                let seen = head(&one, &d).await?;
                check(seen.as_ref().is_some_and(|h| h.head == 1), || {
                    format!("the first after the second appended: got {seen:?}")
                })?;
                let tasks = (0..n).map(|i| {
                    let store = if i % 2 == 0 { one.clone() } else { two.clone() };
                    let (d, e) = (d.clone(), e.clone());
                    tokio::spawn(async move {
                        store
                            .append(&d, &e, &change(1, &format!("client-{i}"), 1))
                            .await
                            .map_err(|e| e.to_string())
                    })
                });
                let mut appended = 0;
                for result in join_all(tasks).await {
                    match result.map_err(|e| e.to_string())?? {
                        AppendResult::Appended { v: 2 } => appended += 1,
                        AppendResult::Stale { head: 2 } => {}
                        other => {
                            return Err(format!("expected appended or stale at 2, got {other:?}"));
                        }
                    }
                }
                check(appended == 1, || {
                    format!("expected one appended across instances, got {appended}")
                })
            }
            .await;
            reports.push(CaseReport {
                name: name.into(),
                outcome: match outcome {
                    Ok(()) => Outcome::Passed,
                    Err(message) => Outcome::Failed(message),
                },
            });
        }
    }
    reports
}
