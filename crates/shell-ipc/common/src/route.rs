//! Shared IPC handler adapters, routing table entries, and declarative
//! [`ipc_routes!`] macro for building handler lists without closure-clone boilerplate.

use std::rc::Rc;

use shell_contract::Batch;
use shell_contract::ipc::{
    CallContext, ChannelKind, Handler, RegisterError, Registry, Reply, Responder,
};
use shell_contract::{IpcError, IpcValue};

use crate::value::Args;

/// One channel's handler entry returned by an app module's `routes` / `entries`.
pub struct Route {
    pub channel: &'static str,
    pub kind: ChannelKind,
    pub handler: Rc<dyn Handler>,
}

/// Handler wrapper for raw `(cx, Vec<IpcValue>, Responder)` closures.
pub struct FnHandler<F>(pub F);

impl<F: Fn(&CallContext, Vec<IpcValue>, Responder)> Handler for FnHandler<F> {
    fn call(&self, cx: &CallContext, args: Vec<IpcValue>, reply: Responder) {
        (self.0)(cx, args, reply)
    }
}

struct Now<F>(F);

impl<F: Fn(&CallContext, Args) -> Reply> Handler for Now<F> {
    fn call(&self, cx: &CallContext, args: Vec<IpcValue>, reply: Responder) {
        reply.reply((self.0)(cx, Args::new(args)))
    }
}

struct Later<F>(F);

impl<F: Fn(&CallContext, Args, Responder)> Handler for Later<F> {
    fn call(&self, cx: &CallContext, args: Vec<IpcValue>, reply: Responder) {
        (self.0)(cx, Args::new(args), reply)
    }
}

/// `ipcMain.handle(channel, fn)` whose answer is ready before returning.
pub fn invoke(
    channel: &'static str,
    handle: impl Fn(&CallContext, Args) -> Reply + 'static,
) -> Route {
    Route {
        channel,
        kind: ChannelKind::Invoke,
        handler: Rc::new(Now(handle)),
    }
}

/// `ipcMain.handle(channel, async fn)` that keeps the responder and answers later.
pub fn invoke_later(
    channel: &'static str,
    handle: impl Fn(&CallContext, Args, Responder) + 'static,
) -> Route {
    Route {
        channel,
        kind: ChannelKind::Invoke,
        handler: Rc::new(Later(handle)),
    }
}

/// `ipcMain.on(channel, fn)`: no reply; an `Err` is logged as an uncaught exception.
pub fn send(
    channel: &'static str,
    handle: impl Fn(&CallContext, Args) -> Result<(), IpcError> + 'static,
) -> Route {
    Route {
        channel,
        kind: ChannelKind::Send,
        handler: Rc::new(Now(move |cx: &CallContext, args| {
            handle(cx, args).map(|()| IpcValue::Undefined)
        })),
    }
}

/// `ipcMain.on` for `ipcRenderer.sendSync`.
pub fn send_sync(
    channel: &'static str,
    handle: impl Fn(&CallContext, Args) -> IpcValue + 'static,
) -> Route {
    Route {
        channel,
        kind: ChannelKind::SendSync,
        handler: Rc::new(Now(move |cx: &CallContext, args| Ok(handle(cx, args)))),
    }
}

/// Register a batch of [`Route`] entries into a [`Registry`].
pub fn register_routes(
    registry: &mut dyn Registry,
    batch: Batch,
    routes: impl IntoIterator<Item = Route>,
) -> Result<(), RegisterError> {
    for route in routes {
        registry.register(batch, route.channel, route.kind, route.handler)?;
    }
    Ok(())
}

/// Register a raw `FnHandler` directly on a [`Registry`].
pub fn register_raw(
    registry: &mut dyn Registry,
    batch: Batch,
    channel: &'static str,
    kind: ChannelKind,
    handler: impl Fn(&CallContext, Vec<IpcValue>, Responder) + 'static,
) -> Result<(), RegisterError> {
    registry.register(batch, channel, kind, Rc::new(FnHandler(handler)))
}

/// Register a synchronous `invoke` handler directly on a [`Registry`].
pub fn register_invoke(
    registry: &mut dyn Registry,
    batch: Batch,
    channel: &'static str,
    handler: impl Fn(&CallContext, Vec<IpcValue>) -> Reply + 'static,
) -> Result<(), RegisterError> {
    register_raw(
        registry,
        batch,
        channel,
        ChannelKind::Invoke,
        move |cx, args, reply| reply.reply(handler(cx, args)),
    )
}

/// Register an async `invoke` handler directly on a [`Registry`].
pub fn register_invoke_later(
    registry: &mut dyn Registry,
    batch: Batch,
    channel: &'static str,
    handler: impl Fn(&CallContext, Vec<IpcValue>, Responder) + 'static,
) -> Result<(), RegisterError> {
    register_raw(registry, batch, channel, ChannelKind::Invoke, handler)
}

/// Register a `send` listener directly on a [`Registry`].
pub fn register_send(
    registry: &mut dyn Registry,
    batch: Batch,
    channel: &'static str,
    handler: impl Fn(&CallContext, Vec<IpcValue>) + 'static,
) -> Result<(), RegisterError> {
    register_raw(
        registry,
        batch,
        channel,
        ChannelKind::Send,
        move |cx, args, reply| {
            handler(cx, args);
            reply.reply(Ok(IpcValue::Undefined))
        },
    )
}

/// Register a `sendSync` handler directly on a [`Registry`].
pub fn register_send_sync(
    registry: &mut dyn Registry,
    batch: Batch,
    channel: &'static str,
    handler: impl Fn(&CallContext, Vec<IpcValue>) -> IpcValue + 'static,
) -> Result<(), RegisterError> {
    register_raw(
        registry,
        batch,
        channel,
        ChannelKind::SendSync,
        move |cx, args, reply| reply.reply(Ok(handler(cx, args))),
    )
}

/// Declaratively build a `Vec<Route>` by cloning a shared state handle once per route.
///
/// ```ignore
/// ipc_routes!(state, {
///     invoke "app:foo" => |s, cx, args| s.foo(cx, args),
///     later "app:bar" => |s, cx, args, reply| s.bar(cx, args, reply),
///     send "app:baz" => |s, cx, args| s.baz(cx, args),
/// })
/// ```
#[macro_export]
macro_rules! ipc_routes {
    (@one $state:expr, invoke $channel:expr => |$s:pat_param, $cx:pat_param, $args:pat_param| $body:expr) => {{
        let state = ::std::clone::Clone::clone(&$state);
        $crate::route::invoke($channel, move |$cx, $args| {
            let $s = &state;
            $body
        })
    }};
    (@one $state:expr, later $channel:expr => |$s:pat_param, $cx:pat_param, $args:pat_param, $reply:pat_param| $body:expr) => {{
        let state = ::std::clone::Clone::clone(&$state);
        $crate::route::invoke_later($channel, move |$cx, $args, $reply| {
            let $s = &state;
            $body
        })
    }};
    (@one $state:expr, send $channel:expr => |$s:pat_param, $cx:pat_param, $args:pat_param| $body:expr) => {{
        let state = ::std::clone::Clone::clone(&$state);
        $crate::route::send($channel, move |$cx, $args| {
            let $s = &state;
            $body
        })
    }};
    (@one $state:expr, sync $channel:expr => |$s:pat_param, $cx:pat_param, $args:pat_param| $body:expr) => {{
        let state = ::std::clone::Clone::clone(&$state);
        $crate::route::send_sync($channel, move |$cx, $args| {
            let $s = &state;
            $body
        })
    }};
    ($state:expr, { $($kind:ident $channel:expr => |$($param:pat_param),+| $body:expr),* $(,)? }) => {
        vec![
            $(
                $crate::ipc_routes!(@one $state, $kind $channel => |$($param),+| $body)
            ),*
        ]
    };
}
