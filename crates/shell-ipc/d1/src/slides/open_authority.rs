use super::engine::RenderOwner;
use super::state::{App, SlideSession, StagedBinding};
use crate::value::thrown;
use shell_contract::IpcError;
use shell_contract::hosts::OwnedEffectsHost;
use shell_contract::runtime::{CancelToken, RendererGeneration};

#[derive(Clone)]
pub(super) struct OpenAuthority {
    pub source: RenderOwner,
    pub cancel: CancelToken,
}

impl OpenAuthority {
    pub fn capture(app: &App, raw: &RenderOwner, cancel: CancelToken) -> Result<Self, IpcError> {
        let source = if app.state.borrow().has_session(raw.view) {
            app.capture_save_owner(raw.view, raw.clone())?
        } else {
            if raw.context.document_lease().is_some() {
                return Err(thrown(
                    "The presentation open owner refers to a released document",
                ));
            }
            raw.clone()
        };
        if cancel.is_cancelled() {
            return Err(thrown("The presentation open request was cancelled"));
        }
        Ok(Self { source, cancel })
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_with(
        &self,
        app: &App,
        raw: &RenderOwner,
        slot: Option<usize>,
        expected: Option<RendererGeneration>,
        initial_owner: RenderOwner,
        mut replacement: Option<SlideSession>,
        staged: StagedBinding,
        run_transition: impl FnOnce(
            &OwnedEffectsHost,
            &mut dyn FnMut(
                &mut shell_contract::runtime::AdmittedDocumentRetirement<'_>,
            ) -> Result<(), String>,
        ) -> Result<(), String>,
    ) -> Result<RenderOwner, IpcError> {
        let effects = app
            .services
            .hosts
            .get::<OwnedEffectsHost>()
            .cloned()
            .ok_or_else(|| thrown("The native document transition host is unavailable"))?;
        let previous = app.state.borrow().binding_of(raw.view);
        let slot = slot.unwrap_or_else(|| app.state.borrow_mut().reserve_open_slot());
        let mut successor = expected
            .as_ref()
            .map(|_| self.source.prepare_document_successor().map_err(thrown))
            .transpose()?;
        let mut retired = None;
        let mut completed_owner = None;
        let result = run_transition(&effects, &mut |retirement| {
            if retired.is_some() {
                return Err("The presentation transition was already applied".into());
            }
            let (old, owner) = app.state.borrow_mut().attach_retiring(
                initial_owner.clone(),
                slot,
                replacement.take(),
                successor.take(),
                expected.as_ref(),
                retirement,
            )?;
            retired = Some(old);
            completed_owner = Some(owner);
            Ok(())
        })
        .map_err(thrown)
        .and_then(|()| staged.commit(previous).map_err(|error| thrown(error.0)));
        drop(retired);
        result?;
        completed_owner
            .ok_or_else(|| thrown("The presentation transition did not publish its owner"))
    }

    pub fn commit(
        &self,
        app: &App,
        raw: &RenderOwner,
        slot: Option<usize>,
        session: Option<SlideSession>,
        staged: StagedBinding,
    ) -> Result<RenderOwner, IpcError> {
        let expected = self.source.context.document_lease().cloned();
        let mut initial_owner = raw.clone();
        if expected.is_none() {
            initial_owner.context = initial_owner
                .context
                .with_document_lease(RendererGeneration::new());
        }
        self.commit_with(
            app,
            raw,
            slot,
            expected,
            initial_owner,
            session,
            staged,
            |effects, apply| {
                effects.with_owned_transition(
                    &self.source,
                    &self.source,
                    &self.cancel,
                    &self.cancel,
                    apply,
                )
            },
        )
    }

    pub fn commit_saved(
        &self,
        app: &App,
        raw: &RenderOwner,
        document: &shell_contract::ipc::NativeSavedDocument,
        session: SlideSession,
        staged: StagedBinding,
    ) -> Result<RenderOwner, IpcError> {
        let previous = app.state.borrow().binding_of(raw.view);
        let expected = previous.and_then(|_| self.source.context.document_lease().cloned());
        let initial_owner = if expected.is_none() {
            document.owner().clone()
        } else {
            raw.clone()
        };
        let target = document.target();
        let extra = target.additional().iter().collect::<Vec<_>>();
        self.commit_with(
            app,
            raw,
            None,
            expected,
            initial_owner,
            Some(session),
            staged,
            |effects, apply| {
                effects.with_native_saved_document_transition(
                    document,
                    raw,
                    &self.cancel,
                    std::slice::from_ref(&self.source),
                    target.cancel(),
                    target.pending(),
                    &extra,
                    &mut |_, retirement| apply(retirement),
                )
            },
        )
    }
}
