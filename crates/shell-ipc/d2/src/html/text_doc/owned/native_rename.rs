use super::*;

#[derive(Clone)]
pub(crate) struct NativeRenameScope {
    pub(crate) snapshot: NativeSaveRevisionSnapshot,
    pub(crate) expected_path: PathBuf,
    pub(crate) destination: NativeRequestOwner,
    pub(crate) participants: Vec<NativeRequestOwner>,
    pub(crate) cancel: CancelToken,
    pub(crate) pending: CancelToken,
    pub(crate) additional: Vec<CancelToken>,
    pub(crate) effects: OwnedEffectsHost,
}

impl NativeRenameScope {
    const PATH_CHANGED: &str = "the native save selection path changed";

    pub(crate) fn as_rename_scope(
        &self,
        participants: &[NativeRequestOwner],
        extra_cancel: Option<&CancelToken>,
    ) -> RenameScope {
        let mut additional = self.additional.clone();
        if let Some(cancel) = extra_cancel {
            additional.push(cancel.clone());
        }
        RenameScope {
            authority: RenameAuthority::Native(self.snapshot.clone(), self.expected_path.clone()),
            participants: participants.to_vec(),
            cancel: self.cancel.clone(),
            pending: self.pending.clone(),
            additional,
            effects: self.effects.clone(),
        }
    }

    pub(crate) fn admit(
        &self,
        effect: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.as_rename_scope(&self.participants, None)
            .admit(Self::PATH_CHANGED, effect)
    }

    fn effect<T>(&self, effect: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.as_rename_scope(&self.participants, None)
            .effect(Self::PATH_CHANGED, effect)
    }

    fn admit_file(
        &self,
        effect: &mut dyn FnMut() -> Result<(), NodeError>,
    ) -> Result<(), NodeError> {
        self.as_rename_scope(&self.participants, None)
            .admit_file_result(Self::PATH_CHANGED, effect)
    }

    pub(crate) fn emit(&self, channel: &str, args: Vec<IpcValue>) -> Result<(), String> {
        self.as_rename_scope(&self.participants, None)
            .emit(Self::PATH_CHANGED, channel, args)
    }

    fn wait_tokens(&self) -> Result<Vec<CancelToken>, String> {
        let binding = self.snapshot.selection().binding();
        let mut tokens = vec![
            self.cancel.clone(),
            self.pending.clone(),
            self.snapshot.loss_token(),
            binding.operation().cancel().clone(),
            binding.operation().shutdown().clone(),
            binding.operation().loss_token(),
        ];
        tokens.extend(self.additional.iter().cloned());
        for owner in std::iter::once(binding.owner())
            .chain(self.snapshot.aliases())
            .chain(self.participants.iter())
        {
            tokens.push(
                owner
                    .loss_token()
                    .ok_or("a native rename owner lifetime is unavailable")?,
            );
        }
        Ok(tokens)
    }
}

impl TextDocs {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_renamed_existing_document(
        self: &Rc<Self>,
        view: ViewId,
        old_path: &Path,
        new_path: &Path,
        authority: &NativeSaveRevisionAuthority,
        expected_path: &Path,
        destination: &NativeRequestOwner,
        participants: &[NativeRequestOwner],
        cancel: &CancelToken,
        pending: &CancelToken,
        additional: &[CancelToken],
        then: Then<()>,
    ) {
        let destination = match self.require_captured_destination(view, destination) {
            Ok(owner) => owner,
            Err(error) => return then(Err(error)),
        };
        let snapshot = match authority.snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return then(Err(kit::error(error))),
        };
        if let Some(active) = self.owned_saves.borrow().get(&view) {
            let same_binding = matches!(
                active.authority(),
                SaveAuthority::Native(binding) if snapshot.selection().matches_binding(binding)
            );
            if !same_binding
                || !active.cancel().same_token(cancel)
                || !active.pending().same_token(pending)
                || !Arc::ptr_eq(
                    &active.destination().context.as_arc(),
                    &destination.context.as_arc(),
                )
            {
                return then(Err(kit::error(
                    "document rename conflicts with its pending save",
                )));
            }
        }
        let effects = match owned_effects(&self.services, "native rename effects are unavailable") {
            Ok(effects) => effects,
            Err(error) => return then(Err(kit::error(error))),
        };
        let participants = std::iter::once(destination.clone())
            .chain(participants.iter().cloned())
            .collect();
        let scope = NativeRenameScope {
            snapshot,
            expected_path: expected_path.to_path_buf(),
            destination,
            participants,
            cancel: cancel.clone(),
            pending: pending.clone(),
            additional: additional.to_vec(),
            effects,
        };
        let old = old_path.to_string_lossy().into_owned();
        let new = new_path.to_string_lossy().into_owned();
        let before = match scope.effect(|| self.snapshot_rename_before(view, &old)) {
            Ok(value) => value,
            Err(error) => return then(Err(kit::error(error))),
        };
        let next_open = if before.1.as_deref() == Some(old.as_str()) {
            Some(new.clone())
        } else {
            before.1.clone()
        };
        let next_save = Some(new.clone());
        let tracked = before.0;
        let prepare = self.hooks.native_save_asset_paths.clone();
        let target = scope.destination.clone();
        let worker_open = next_open.clone();
        let worker_save = next_save.clone();
        let docs = Rc::clone(self);
        kit::on_worker(
            &self.services,
            move || {
                catch_worker("native rename asset preparation panicked", || {
                    prepare(
                        &target,
                        tracked,
                        worker_open.as_deref(),
                        worker_save.as_deref(),
                    )
                })
            },
            move |prepared| {
                let grant = match prepared {
                    Ok(grant) => grant,
                    Err(error) => return then(Err(kit::error(error))),
                };
                let commit_docs = Rc::clone(&docs);
                let commit_scope = scope.clone();
                let wait_scope = scope.clone();
                let commit_old = old.clone();
                let commit_new = new.clone();
                let after_docs = Rc::clone(&docs);
                docs.drive_asset_stage(
                    grant,
                    "native rename asset wait panicked",
                    move |commit| {
                        commit_scope.effect(|| {
                            commit_docs.apply_rename_paths(
                                view,
                                &commit_old,
                                &commit_new,
                                &before,
                                &next_open,
                                &next_save,
                                "the document changed while its native rename was prepared",
                                commit,
                            )
                        })
                    },
                    move || wait_scope.wait_tokens(),
                    None,
                    Box::new(move |staged| {
                        if let Err(error) = staged {
                            return then(Err(kit::error(error)));
                        }
                        let html = after_docs.ch.app == "html";
                        let worker = scope.clone();
                        let (from, to) = (old.clone(), new.clone());
                        let done_docs = Rc::clone(&after_docs);
                        kit::on_worker(
                            &after_docs.services,
                            move || {
                                catch_worker("native rename asset worker panicked", || {
                                    rename_assets_authorized(html, &from, &to, &mut |effect| {
                                        worker.admit_file(effect)
                                    })
                                    .map_err(|error| error.message)
                                })
                            },
                            move |result| {
                                if let Err(error) = result {
                                    return then(Err(kit::error(error)));
                                }
                                let recovery = done_docs.recovery.clone();
                                let recovery_scope = scope.clone();
                                let next = new.clone();
                                recovery.renamed_native_async(
                                    view,
                                    &old,
                                    &next,
                                    recovery_scope,
                                    Box::new(move |result| {
                                        if let Err(error) = result {
                                            return then(Err(kit::error(error)));
                                        }
                                        then(
                                            scope
                                                .emit(
                                                    done_docs.ch.file_renamed,
                                                    vec![new.into_ipc()],
                                                )
                                                .map_err(kit::error),
                                        );
                                    }),
                                );
                            },
                        );
                    }),
                );
            },
        );
    }
}
