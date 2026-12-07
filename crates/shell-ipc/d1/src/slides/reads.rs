//! Read queries of the open deck and the comment and link edits: notes,
//! comments, links, header and footer, transition, show timing, animations,
//! morph keys.

use main_core::packages::electron_utils::author_name::configured_author_name;
use main_core::packages::electron_utils::safe_external_url::{
    SafeExternalUrlOptions, safe_external_url,
};
use main_core::slides::session_state::OpSource;
use shell_contract::ipc::CallContext;
use shell_contract::runtime::PathName;
use shell_contract::{IpcError, IpcValue};

use super::engine::{EngineError, TxnRequest};
use super::session::{null, op, prop, render_owner, slide_index, target};
use super::state::{App, SlideSession};
use super::{Route, now};
use crate::host::path_string;
use crate::value::{Args, as_str, field, obj, or_null, string, thrown};

type Reply = Result<IpcValue, IpcError>;

pub fn routes(app: &App) -> Vec<Route> {
    vec![
        now(app, "slides:get-notes", get_notes),
        now(app, "slides:get-comments", get_comments),
        now(app, "slides:get-all-comments", get_all_comments),
        super::now_render(app, "slides:add-comment", add_comment),
        super::now_render(app, "slides:delete-comment", delete_comment),
        now(app, "slides:get-link", get_link),
        super::now_render(app, "slides:set-link", set_link),
        now(app, "slides:get-slide-links", get_slide_links),
        now(app, "slides:get-run-links", get_run_links),
        now(app, "slides:get-header-footer", get_header_footer),
        now(app, "slides:get-transition", get_transition),
        now(app, "slides:get-show-timing", get_show_timing),
        now(app, "slides:get-animations", get_animations),
        now(app, "slides:get-shape-keys", get_shape_keys),
    ]
}

impl App {
    /// `commentAuthorName()`: Settings > General author name, else the OS account
    fn comment_author_name(&self) -> String {
        let user_data = path_string(self.services.paths.path(PathName::UserData));
        let username = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok();
        configured_author_name(&user_data, username.as_deref())
    }
}

/// `session?.opened.deck.slides[slideIndex]`: run `read` on the slide, or return `fallback`.
fn read_slide(
    app: &App,
    cx: &CallContext,
    slide: &IpcValue,
    fallback: impl FnOnce() -> IpcValue,
    read: impl FnOnce(&SlideSession, usize) -> Result<IpcValue, EngineError>,
) -> Reply {
    let state = app.state.borrow();
    let Some(s) = state.session(cx.sender.view) else {
        return Ok(fallback());
    };
    let len = app
        .engine
        .slide_paths(s.deck())
        .map_err(|e| thrown(e.0))?
        .len();
    match slide_index(slide, len) {
        Some(index) => read(s, index).map_err(|e| thrown(e.0)),
        None => Ok(fallback()),
    }
}

pub fn get_notes(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || string(""),
        |s, i| app.engine.slide_notes(s.deck(), i).map(string),
    )
}

pub fn get_comments(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || IpcValue::Array(Vec::new()),
        |s, i| app.engine.slide_comments(s.deck(), i),
    )
}

pub fn get_all_comments(app: &App, cx: &CallContext, _args: Args) -> Reply {
    let state = app.state.borrow();
    let Some(s) = state.session(cx.sender.view) else {
        return Ok(IpcValue::Array(Vec::new()));
    };
    let count = app
        .engine
        .slide_paths(s.deck())
        .map_err(|e| thrown(e.0))?
        .len();
    let comments = (0..count)
        .map(|i| {
            app.engine
                .slide_comments(s.deck(), i)
                .map_err(|e| thrown(e.0))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(IpcValue::Array(comments))
}

/// A comment op, answering the slide's comments
fn comment_edit(
    app: &App,
    cx: &CallContext,
    args: &Args,
    build: impl FnOnce(&App, &IpcValue) -> IpcValue,
) -> Reply {
    let op_value = args.get(0);
    let mut state = app.state.borrow_mut();
    let Some(s) = state.session_mut(cx.sender.view) else {
        return null();
    };
    let slide = prop(op_value, "slideIndex")?;
    let len = app
        .engine
        .slide_paths(s.deck())
        .map_err(|e| thrown(e.0))?
        .len();
    let Some(index) = slide_index(slide, len) else {
        return null();
    };
    let o = build(app, slide);
    if app
        .session_txn(
            s,
            &render_owner(cx)?,
            TxnRequest::atomic(vec![o]),
            OpSource::Edit,
        )?
        .is_none()
    {
        return null();
    }
    s.core.mark_meta_dirty();
    app.engine
        .slide_comments(s.deck(), index)
        .map_err(|e| thrown(e.0))
}

pub fn add_comment(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0).clone();
    comment_edit(app, cx, &args, |app, slide| {
        op("addComment")
            .set("target", target(slide, None))
            .set("author", string(app.comment_author_name()))
            .set("text", field(&op_value, "text").clone())
            .build()
    })
}

pub fn delete_comment(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0).clone();
    comment_edit(app, cx, &args, |_, slide| {
        op("deleteComment")
            .set("target", target(slide, None))
            .set("authorId", field(&op_value, "authorId").clone())
            .set("idx", field(&op_value, "idx").clone())
            .build()
    })
}

pub fn get_link(app: &App, cx: &CallContext, args: Args) -> Reply {
    let state = app.state.borrow();
    let Some(s) = state.session(cx.sender.view) else {
        return null();
    };
    app.engine
        .element_link(s.deck(), args.get(0), args.get(1))
        .map_err(|e| thrown(e.0))
}

/// the schemes a deck link may carry into the package (`DECK_LINK_PROTOCOLS`)
fn deck_link_protocols() -> SafeExternalUrlOptions {
    SafeExternalUrlOptions {
        allowed_protocols: Some(vec!["http:".into(), "https:".into(), "mailto:".into()]),
    }
}

pub fn set_link(app: &App, cx: &CallContext, args: Args) -> Reply {
    let op_value = args.get(0);
    app.with_session(cx.sender.view, |app, s| {
        let link = prop(op_value, "target");
        // a javascript: or file: target must never be saved into the package
        if let Ok(link) = link
            && as_str(field(link, "kind")) == Some("url")
            && safe_external_url(as_str(field(link, "url")), Some(&deck_link_protocols())).is_none()
        {
            return null();
        }
        let slide = prop(op_value, "slideIndex")?;
        let o = op("setLink")
            .set("target", target(slide, Some(field(op_value, "sourceId"))))
            .set("link", field(op_value, "target").clone())
            .build();
        let owner = render_owner(cx)?;
        Ok(
            match app.session_txn(s, &owner, TxnRequest::atomic(vec![o]), OpSource::Edit)? {
                Some(_) => or_null(app.rebuild_slide(s, &owner, slide)?),
                None => IpcValue::Null,
            },
        )
    })
}

fn map_links(
    app: &App,
    cx: &CallContext,
    fetch: impl FnOnce(&SlideSession) -> Result<IpcValue, EngineError>,
    map_item: impl Fn(IpcValue) -> IpcValue,
) -> Reply {
    let state = app.state.borrow();
    let Some(s) = state.session(cx.sender.view) else {
        return Ok(IpcValue::Array(Vec::new()));
    };
    let IpcValue::Array(items) = fetch(s).map_err(|e| thrown(e.0))? else {
        return Ok(IpcValue::Array(Vec::new()));
    };
    Ok(IpcValue::Array(items.into_iter().map(map_item).collect()))
}

pub fn get_slide_links(app: &App, cx: &CallContext, args: Args) -> Reply {
    map_links(
        app,
        cx,
        |s| app.engine.slide_links(s.deck(), args.get(0)),
        |item| {
            obj([
                ("sourceId", field(&item, "elementId").clone()),
                ("target", field(&item, "target").clone()),
            ])
        },
    )
}

pub fn get_run_links(app: &App, cx: &CallContext, args: Args) -> Reply {
    map_links(
        app,
        cx,
        |s| app.engine.run_links(s.deck(), args.get(0)),
        |item| match item {
            // `{ elementId, ...rest }` -> `{ sourceId: elementId, ...rest }`
            IpcValue::Object(entries) => {
                let element_id = entries
                    .iter()
                    .find(|(k, _)| k == "elementId")
                    .map_or(IpcValue::Undefined, |(_, v)| v.clone());
                let mut out = vec![("sourceId".to_owned(), element_id)];
                out.extend(entries.into_iter().filter(|(k, _)| k != "elementId"));
                IpcValue::Object(out)
            }
            other => other,
        },
    )
}

pub fn get_header_footer(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || {
            obj([
                ("footer", IpcValue::Null),
                ("slideNum", IpcValue::Bool(false)),
                ("date", IpcValue::Null),
            ])
        },
        |s, i| app.engine.header_footer(s.deck(), i),
    )
}

pub fn get_transition(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || string("none"),
        |s, i| app.engine.slide_transition(s.deck(), i),
    )
}

pub fn get_show_timing(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || {
            obj([
                ("advanceMs", IpcValue::Null),
                ("narrationIds", IpcValue::Array(Vec::new())),
            ])
        },
        |s, i| app.engine.show_timing(s.deck(), i),
    )
}

pub fn get_animations(app: &App, cx: &CallContext, args: Args) -> Reply {
    let labels: Vec<(String, String)> = [
        ("text", "labelTextBox"),
        ("shape", "labelShape"),
        ("picture", "labelPicture"),
        ("group", "labelGroup"),
        ("table", "labelTable"),
        ("chart", "labelChart"),
        ("passthrough", "labelObject"),
        ("object", "labelObject"),
    ]
    .into_iter()
    .map(|(kind, key)| (kind.to_owned(), app.tm(key, &[])))
    .collect();
    read_slide(
        app,
        cx,
        args.get(0),
        || IpcValue::Array(Vec::new()),
        |s, i| app.engine.animations(s.deck(), i, &labels),
    )
}

pub fn get_shape_keys(app: &App, cx: &CallContext, args: Args) -> Reply {
    read_slide(
        app,
        cx,
        args.get(0),
        || IpcValue::Array(Vec::new()),
        |s, i| app.engine.shape_keys(s.deck(), i),
    )
}
