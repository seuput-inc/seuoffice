//! The server's decisions as pure functions of the stored epoch head and one
//! frame. The socket and store shell in `server.rs` carries them out.

use std::sync::Arc;

use crate::store::{AppendRequest, EpochHead};
use crate::wire::{ErrorCode, Hello, Submit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelloDecision {
    NeedBase,
    Wait,
    /// `SchemaMismatch`, `Reset`, `Forbidden` or `Superseded`
    Reject(ErrorCode),
    Welcome(Welcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Welcome {
    pub epoch: EpochHead,
    /// `None`: issue a new client id
    pub client: Option<String>,
    /// the connection attempt welcomed
    pub attempt: u64,
    pub start: u64,
    pub send_base: bool,
}

pub struct HelloContext<'a> {
    /// another socket of the document was already asked for the base
    pub seeding: bool,
    /// the user who was issued `hello.resume.client` in this epoch, when the server knows
    pub owner: Option<&'a str>,
    /// the user saying hello
    pub user: &'a str,
    /// the user may edit; only an editor seeds an epoch
    pub can_edit: bool,
    /// the hash of the file the host holds as current, when it said
    pub current_hash: Option<&'a str>,
    /// the highest connection attempt welcomed for `hello.resume.client` in this epoch
    pub welcomed: Option<u64>,
}

pub fn decide_hello(epoch: Option<&EpochHead>, hello: &Hello, cx: &HelloContext) -> HelloDecision {
    // Someone else's client id is not this user's to resume or to supersede
    let resume = match cx.owner {
        None => hello.resume.as_ref(),
        Some(owner) if owner == cx.user => hello.resume.as_ref(),
        Some(_) => None,
    };
    let Some(epoch) = epoch else {
        if resume.is_some() {
            return HelloDecision::Reject(ErrorCode::Reset);
        }
        if cx.seeding || !cx.can_edit {
            return HelloDecision::Wait;
        }
        // A stale copy must not become the document everyone edits
        if let Some(current) = cx.current_hash
            && hello.file_hash != current
        {
            return HelloDecision::Reject(ErrorCode::Forbidden);
        }
        return HelloDecision::NeedBase;
    };
    if epoch.format != hello.format {
        return HelloDecision::Reject(ErrorCode::SchemaMismatch);
    }
    if let Some(resume) = resume {
        // A version past the head cannot belong to this epoch's log
        if resume.epoch != epoch.id || resume.v > epoch.head {
            return HelloDecision::Reject(ErrorCode::Reset);
        }
        // The client opened a newer connection since this one, and the server already took it
        if let Some(welcomed) = cx.welcomed
            && resume.attempt < welcomed
        {
            return HelloDecision::Reject(ErrorCode::Superseded);
        }
        return HelloDecision::Welcome(Welcome {
            epoch: epoch.clone(),
            client: Some(resume.client.clone()),
            attempt: resume.attempt,
            start: resume.v,
            send_base: false,
        });
    }
    HelloDecision::Welcome(Welcome {
        epoch: epoch.clone(),
        client: None,
        attempt: 0,
        start: 0,
        send_base: hello.file_hash != epoch.base_hash,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum SubmitDecision {
    /// `BadFrame` or `Forbidden`
    Reject(ErrorCode),
    Append(AppendRequest),
}

pub struct Sender<'a> {
    /// `None` until the socket was welcomed
    pub client: Option<&'a str>,
    pub can_edit: bool,
    pub author: &'a str,
}

pub fn decide_submit(sender: &Sender, submit: Submit) -> SubmitDecision {
    let Some(client) = sender.client else {
        return SubmitDecision::Reject(ErrorCode::BadFrame);
    };
    if !sender.can_edit {
        return SubmitDecision::Reject(ErrorCode::Forbidden);
    }
    SubmitDecision::Append(AppendRequest {
        base: submit.base,
        client: client.to_owned(),
        seq: submit.seq,
        author: sender.author.to_owned(),
        ops: Arc::from(submit.ops),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Format;
    use crate::wire::Resume;

    fn format() -> Format {
        Format {
            name: "toy".into(),
            schema: 1,
        }
    }

    fn hello(resume: Option<Resume>) -> Hello {
        Hello {
            presence: false,
            format: format(),
            file_hash: "a".repeat(64),
            resume,
        }
    }

    fn epoch() -> EpochHead {
        EpochHead {
            id: "e".into(),
            format: format(),
            base_hash: "b".repeat(64),
            head: 3,
            saved: 0,
        }
    }

    fn cx() -> HelloContext<'static> {
        HelloContext {
            seeding: false,
            owner: None,
            user: "u",
            can_edit: true,
            current_hash: None,
            welcomed: None,
        }
    }

    fn resume(v: u64, attempt: u64) -> Option<Resume> {
        Some(Resume {
            epoch: "e".into(),
            client: "c".into(),
            v,
            attempt,
        })
    }

    #[test]
    fn without_an_epoch_an_editor_seeds_and_the_others_wait() {
        assert_eq!(
            decide_hello(None, &hello(None), &cx()),
            HelloDecision::NeedBase
        );
        let seeding = HelloContext {
            seeding: true,
            ..cx()
        };
        assert_eq!(
            decide_hello(None, &hello(None), &seeding),
            HelloDecision::Wait
        );
        let viewer = HelloContext {
            can_edit: false,
            ..cx()
        };
        assert_eq!(
            decide_hello(None, &hello(None), &viewer),
            HelloDecision::Wait
        );
        let other = "f".repeat(64);
        let stale = HelloContext {
            current_hash: Some(&other),
            ..cx()
        };
        assert_eq!(
            decide_hello(None, &hello(None), &stale),
            HelloDecision::Reject(ErrorCode::Forbidden)
        );
        assert_eq!(
            decide_hello(None, &hello(resume(0, 1)), &cx()),
            HelloDecision::Reject(ErrorCode::Reset)
        );
    }

    #[test]
    fn a_resume_continues_only_its_own_epoch_and_newest_attempt() {
        let e = epoch();
        assert_eq!(
            decide_hello(Some(&e), &hello(resume(4, 1)), &cx()),
            HelloDecision::Reject(ErrorCode::Reset)
        );
        let newer = HelloContext {
            welcomed: Some(3),
            ..cx()
        };
        assert_eq!(
            decide_hello(Some(&e), &hello(resume(1, 2)), &newer),
            HelloDecision::Reject(ErrorCode::Superseded)
        );
        let HelloDecision::Welcome(w) = decide_hello(Some(&e), &hello(resume(2, 3)), &newer) else {
            panic!("welcome")
        };
        assert_eq!(
            (w.client.as_deref(), w.start, w.attempt, w.send_base),
            (Some("c"), 2, 3, false)
        );
        // another user's client id is a fresh hello
        let stranger = HelloContext {
            owner: Some("someone else"),
            welcomed: Some(9),
            ..cx()
        };
        let HelloDecision::Welcome(w) = decide_hello(Some(&e), &hello(resume(2, 1)), &stranger)
        else {
            panic!("welcome")
        };
        assert_eq!((w.client, w.start, w.send_base), (None, 0, true));
    }

    #[test]
    fn another_format_or_schema_cannot_join() {
        let mut other = hello(None);
        other.format.schema = 2;
        assert_eq!(
            decide_hello(Some(&epoch()), &other, &cx()),
            HelloDecision::Reject(ErrorCode::SchemaMismatch)
        );
    }

    #[test]
    fn only_a_welcomed_editor_appends() {
        let submit = || Submit {
            seq: 1,
            base: 0,
            ops: vec![],
        };
        let unwelcomed = Sender {
            client: None,
            can_edit: true,
            author: "u",
        };
        assert_eq!(
            decide_submit(&unwelcomed, submit()),
            SubmitDecision::Reject(ErrorCode::BadFrame)
        );
        let viewer = Sender {
            client: Some("c"),
            can_edit: false,
            author: "u",
        };
        assert_eq!(
            decide_submit(&viewer, submit()),
            SubmitDecision::Reject(ErrorCode::Forbidden)
        );
    }
}
