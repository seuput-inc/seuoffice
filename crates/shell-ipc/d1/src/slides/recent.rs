//! One FIFO owns every recent-list read/modify/write. A moved path is read raw
//! because the old file no longer exists when the shell publishes its new name.
use super::state::App;
use crate::owned_rename::{RenameAuthority, RenameScope};
use main_core::node_fs::NodeError;
use main_core::packages::electron_utils::atomic_write::owned::{self, Admission};
use main_core::shell::app_settings::queue;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::ipc::NativeRequestOwner;
use shell_contract::runtime::CancelToken;
use shell_contract::slides::OwnedRecentMove;
use std::sync::{Arc, mpsc};

enum Mutation {
    Push(String),
    Move(String, String),
}

fn apply(path: &str, mutation: Mutation, admission: Option<&Admission>) -> Result<(), String> {
    let read = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let value = match mutation {
        Mutation::Push(path) => {
            let previous = read
                .and_then(|value| serde_json::from_value::<Vec<String>>(value).ok())
                .unwrap_or_default();
            let mut next = vec![path.clone()];
            next.extend(previous.into_iter().filter(|candidate| {
                candidate != &path && std::path::Path::new(candidate).exists()
            }));
            next.truncate(10);
            Some(serde_json::to_vec(&next).map_err(|error| error.to_string())?)
        }
        Mutation::Move(previous, next) => match read {
            Some(serde_json::Value::Array(mut values)) => {
                for value in &mut values {
                    if value.as_str() == Some(&previous) {
                        *value = serde_json::Value::String(next.clone());
                    }
                }
                Some(serde_json::to_vec(&values).map_err(|error| error.to_string())?)
            }
            _ => None,
        },
    };
    if let Some(bytes) = value {
        if let Some(admission) = admission {
            let _ = owned::write_file(path, &bytes, admission.clone());
        } else {
            let _ = std::fs::write(path, bytes);
        }
    }
    if let Some(admission) = admission {
        owned::admitted(admission, || ()).map_err(|error| error.message)?;
    }
    Ok(())
}

pub(super) fn push_unowned(path: String, document: String) {
    queue::for_path(&path).submit(move |completion| {
        let _ = apply(&path, Mutation::Push(document), None);
        drop(completion);
    });
}

pub(super) fn push_owned(
    path: String,
    document: String,
    admission: Admission,
) -> Result<(), String> {
    let (send, receive) = mpsc::sync_channel(1);
    queue::for_path(&path).submit(move |completion| {
        let result = apply(&path, Mutation::Push(document), Some(&admission));
        drop(completion);
        let _ = send.send(result);
    });
    receive
        .recv()
        .map_err(|_| "The recent-list worker was released".to_owned())?
}

impl App {
    pub(super) fn prepare_recent_move_with(
        &self,
        authority: RenameAuthority,
        targets: Vec<NativeRequestOwner>,
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        effects: &OwnedEffectsHost,
    ) -> Result<OwnedRecentMove, String> {
        let scope = RenameScope::with_effects(
            effects.clone(),
            authority,
            targets,
            cancel,
            pending,
            additional,
        );
        scope.check().map_err(|error| error.message)?;
        let path = super::super::host::path_string(
            self.services
                .paths
                .path(shell_contract::runtime::PathName::UserData)
                .join("slides-recent.json"),
        );
        let core = self.services.core.clone();
        let admission: Admission = Arc::new(move |effect| {
            let (send, receive) = mpsc::sync_channel(1);
            let scope = scope.clone();
            core.post(Box::new(move || {
                let result = scope.effect(|| Ok(effect())).map_err(|error| NodeError {
                    code: None,
                    message: error.message,
                });
                let _ = send.send(result);
            }));
            receive.recv().map_err(|_| NodeError {
                code: None,
                message: "The recent-list core dispatcher was released".into(),
            })?
        });
        Ok(Box::new(move |old, new, done| {
            queue::for_path(&path).submit(move |completion| {
                let result = apply(&path, Mutation::Move(old, new), Some(&admission));
                drop(completion);
                done(result);
            })
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_missing_old_path_keeps_its_position_and_raw_entries() {
        let dir =
            std::env::temp_dir().join(format!("slides-recent-move-{}", jscompat::random_uuid()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("slides-recent.json");
        std::fs::write(&path, br#"["before","old","after",null]"#).unwrap();
        apply(
            path.to_str().unwrap(),
            Mutation::Move("old".into(), "new".into()),
            None,
        )
        .unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, serde_json::json!(["before", "new", "after", null]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refused_owned_recent_write_keeps_the_previous_list_and_reports_refusal() {
        let dir =
            std::env::temp_dir().join(format!("slides-recent-refused-{}", jscompat::random_uuid()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("slides-recent.json");
        std::fs::write(&path, br#"["old"]"#).unwrap();
        let admission: Admission = Arc::new(|_| {
            Err(NodeError {
                code: None,
                message: "released owner".into(),
            })
        });
        assert_eq!(
            apply(
                path.to_str().unwrap(),
                Mutation::Move("old".into(), "new".into()),
                Some(&admission)
            ),
            Err("released owner".into())
        );
        assert_eq!(std::fs::read(&path).unwrap(), br#"["old"]"#);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
