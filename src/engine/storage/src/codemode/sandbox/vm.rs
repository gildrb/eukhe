use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use rquickjs::context::{intrinsic, EvalOptions};
use rquickjs::{Context, Ctx, Function, Object, Persistent, Runtime, Value};
use tokio::sync::mpsc::UnboundedSender;

use super::super::types::{CodemodeCallTarget, CodemodeOutputItem, TextOrigin};
use super::Prelude;

pub(super) const HOST_SOURCE: &str = include_str!("host.js");
pub(super) const PRELUDE_SOURCE: &str = include_str!("prelude.js");
pub(super) const STORE_BOUNDARY_V1_SOURCE: &str = include_str!("store-replay/v1.js");

type Intrinsics = (
  intrinsic::Date,
  intrinsic::Eval,
  intrinsic::RegExpCompiler,
  intrinsic::RegExp,
  intrinsic::Json,
  intrinsic::Proxy,
  intrinsic::MapSet,
  intrinsic::TypedArrays,
  intrinsic::Promise,
);

pub(super) struct VmData {
  pub(super) code: String,
  pub(super) tools_json: String,
  pub(super) globals_json: String,
  pub(super) store_json: String,
  pub(super) memory_limit_bytes: Option<usize>,
  pub(super) max_stack_bytes: usize,
  pub(super) started_at: f64,
  pub(super) seed: u32,
  pub(super) fingerprint: String,
  pub(super) prelude: Prelude,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct VmDelivery {
  pub(super) seq: u64,
  pub(super) now: f64,
  pub(super) id: u64,
  pub(super) ok: bool,
  pub(super) payload: Option<String>,
  pub(super) properties: Option<String>,
}

#[derive(Debug)]
pub(super) enum VmCommand {
  Deliver(VmDelivery),
  Stop,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum VmMessage {
  Started {
    fingerprint: String,
  },
  Call {
    id: u64,
    target: CodemodeCallTarget,
    name: String,
    args: Option<String>,
  },
  Output(CodemodeOutputItem),
  Idle {
    seq: u64,
    issued: u64,
  },
  Done(VmDone),
  Crash {
    message: String,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct VmDone {
  pub(super) outcome: VmDoneOutcome,
  pub(super) during: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum VmDoneOutcome {
  Completed {
    value: Option<String>,
    writes: String,
  },
  Failed {
    error: String,
  },
}

pub(super) fn run_vm(
  data: VmData,
  post: &UnboundedSender<VmMessage>,
  commands: &Receiver<VmCommand>,
  stop: &Arc<AtomicBool>,
) {
  let counters = Arc::new(Counters::default());
  (start_vm(data, post, stop, &counters)).map_or_else(
    |error| crash(post, commands, &error),
    |vm| serve(&vm, post, commands, stop, &counters),
  );
}

#[derive(Debug, thiserror::Error)]
enum VmError {
  #[error("{0}")]
  QuickJs(#[from] rquickjs::Error),
  #[error("The sandbox failed to start: {thrown}")]
  StartThrew { thrown: String },
  #[error("{thrown}")]
  ApiThrew { thrown: String },
  #[error("Execution interrupted")]
  Interrupted,
  #[error("Promise job failed")]
  PromiseJob,
  #[error(
        "Sandbox bridge broken: {source}. The script may have modified built-ins such as a prototype's toJSON."
    )]
  Bridge {
    #[source]
    source: BridgeDecodeError,
  },
  #[error("Result {id} has sequence number {seq}, expected {expected} or later, once")]
  OutOfOrder { id: u64, seq: u64, expected: u64 },
}

#[derive(Debug, thiserror::Error)]
enum BridgeDecodeError {
  #[error("bridge message is not valid JSON")]
  NotJson {
    #[source]
    source: serde_json::Error,
  },
  #[error("bridge message is not four values")]
  NotFourValues,
  #[error("bridge message has a malformed field")]
  MalformedField,
  #[error("a call has no numeric id")]
  NoCallId,
  #[error("unknown output kind")]
  UnknownOutputKind,
  #[error("done has no ok flag")]
  NoOkFlag,
  #[error("unknown message kind")]
  UnknownKind,
}

#[derive(Default)]
struct Counters {
  issued: AtomicU64,
  current: AtomicU64,
}

struct Vm {
  api: Persistent<Object<'static>>,
  context: Context,
  #[expect(dead_code, reason = "held after the context for drop order")]
  runtime: Runtime,
}

fn start_vm(
  data: VmData,
  post: &UnboundedSender<VmMessage>,
  stop: &Arc<AtomicBool>,
  counters: &Arc<Counters>,
) -> Result<Vm, VmError> {
  let runtime = Runtime::new()?;
  if let Some(limit) = data.memory_limit_bytes {
    runtime.set_memory_limit(limit);
  }
  runtime.set_max_stack_size(data.max_stack_bytes);
  let interrupt = Arc::clone(stop);
  runtime.set_interrupt_handler(Some(Box::new(move || interrupt.load(Ordering::SeqCst))));
  let context = Context::custom::<Intrinsics>(&runtime)?;
  let api = context.with(|ctx| setup(&ctx, &data, post, counters))?;
  let _ = post.send(VmMessage::Started {
    fingerprint: data.fingerprint,
  });
  let vm = Vm {
    api,
    context,
    runtime,
  };
  let compiled = vm.context.with(|ctx| -> Result<bool, VmError> {
    let api = restore(&ctx, &vm.api)?;
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some("codemode.js".to_owned());
    let source = format!("(async (tools, console) => {{{}\n}})", data.code);
    match ctx.eval_with_options::<Function, _>(source, options) {
      Ok(script) => {
        call_api::<_, Value>(&ctx, &api, "run", (script,))?;
        Ok(true)
      }
      Err(rquickjs::Error::Exception) => {
        let error = ctx.catch();
        let described: String = call_api(&ctx, &api, "describe", (error,))?;
        let _ = post.send(VmMessage::Done(VmDone {
          outcome: VmDoneOutcome::Failed { error: described },
          during: None,
        }));
        Ok(false)
      }
      Err(error) => Err(VmError::from(error)),
    }
  })?;
  if compiled {
    drain(&vm, stop)?;
    let _ = post.send(VmMessage::Idle {
      seq: 0,
      issued: counters.issued.load(Ordering::SeqCst),
    });
  }
  Ok(vm)
}

fn setup(
  ctx: &Ctx<'_>,
  data: &VmData,
  post: &UnboundedSender<VmMessage>,
  counters: &Arc<Counters>,
) -> Result<Persistent<Object<'static>>, VmError> {
  let result = (|| -> rquickjs::Result<Persistent<Object<'static>>> {
    let mut options = EvalOptions::default();
    options.filename = Some("codemode-prelude.js".to_owned());
    let host: Function = ctx.eval_with_options(HOST_SOURCE, options)?;
    let host: Object = host.call((data.started_at, data.seed))?;
    let mut options = EvalOptions::default();
    options.filename = Some("codemode-prelude.js".to_owned());
    let prelude: Function = ctx.eval_with_options(data.prelude.source(), options)?;
    let sender = post.clone();
    let counters = Arc::clone(counters);
    let receive = Function::new(ctx.clone(), move |text: String| {
      bridge(&text, &sender, &counters);
    })?;
    let make_bridge: Function = host.get("bridge")?;
    let bridge: Function = make_bridge.call((receive,))?;
    let api: Object = prelude.call((
      bridge,
      data.tools_json.as_str(),
      data.globals_json.as_str(),
      data.store_json.as_str(),
    ))?;
    api.set("setNow", host.get::<_, Function>("setNow")?)?;
    api.set("describe", host.get::<_, Function>("describe")?)?;
    Ok(Persistent::save(ctx, api))
  })();
  result.map_err(|error| match error {
    rquickjs::Error::Exception => VmError::StartThrew {
      thrown: thrown_text(&ctx.catch()),
    },
    other => VmError::QuickJs(other),
  })
}

fn thrown_text(value: &Value<'_>) -> String {
  if let Some(object) = value.as_object() {
    let name: Option<String> = object.get("name").ok();
    let message: Option<String> = object.get("message").ok();
    if let (Some(name), Some(message)) = (name.as_deref(), message.as_deref()) {
      return format!("{name}: {message}");
    }
    return name
      .or(message)
      .unwrap_or_else(|| "unknown error".to_owned());
  }
  value
    .as_string()
    .and_then(|text| text.to_string().ok())
    .unwrap_or_else(|| "unknown error".to_owned())
}

fn restore<'js>(ctx: &Ctx<'js>, api: &Persistent<Object<'static>>) -> Result<Object<'js>, VmError> {
  Ok(api.clone().restore(ctx)?)
}

fn call_api<'js, A, R>(ctx: &Ctx<'js>, api: &Object<'js>, name: &str, args: A) -> Result<R, VmError>
where
  A: rquickjs::function::IntoArgs<'js>,
  R: rquickjs::FromJs<'js>,
{
  let function: Function = api.get(name)?;
  function.call(args).map_err(|error| match error {
    rquickjs::Error::Exception => {
      let thrown = ctx.catch();
      if thrown.is_null() || thrown.is_undefined() {
        VmError::Interrupted
      } else {
        VmError::ApiThrew {
          thrown: thrown_text(&thrown),
        }
      }
    }
    other => VmError::QuickJs(other),
  })
}

fn bridge(text: &str, post: &UnboundedSender<VmMessage>, counters: &Counters) {
  let message = decode_bridge(text, counters).unwrap_or_else(|source| VmMessage::Crash {
    message: VmError::Bridge { source }.to_string(),
  });
  let _ = post.send(message);
}

fn decode_bridge(text: &str, counters: &Counters) -> Result<VmMessage, BridgeDecodeError> {
  let parts: Vec<serde_json::Value> =
    serde_json::from_str(text).map_err(|source| BridgeDecodeError::NotJson { source })?;
  let Ok([kind, a, b, c]) = <[serde_json::Value; 4]>::try_from(parts) else {
    return Err(::core::convert::Into::into(
      BridgeDecodeError::NotFourValues,
    ));
  };
  let text_of = |value: &serde_json::Value| -> Result<String, BridgeDecodeError> {
    value
      .as_str()
      .map(str::to_owned)
      .ok_or(BridgeDecodeError::MalformedField)
  };
  let optional_text = |value: &serde_json::Value| -> Result<Option<String>, BridgeDecodeError> {
    if value.is_null() {
      Ok(None)
    } else {
      text_of(value).map(Some)
    }
  };
  let kind = kind.as_str();
  if let Some(kind @ ("call" | "global")) = kind {
    let Some(id) = a.as_u64() else {
      return Err(::core::convert::Into::into(BridgeDecodeError::NoCallId));
    };
    counters.issued.fetch_add(1, Ordering::SeqCst);
    Ok(VmMessage::Call {
      id,
      target: if kind == "call" {
        CodemodeCallTarget::Tool
      } else {
        CodemodeCallTarget::Global
      },
      name: text_of(&b)?,
      args: optional_text(&c)?,
    })
  } else if kind == Some("output") {
    let output_kind = text_of(&a)?;
    let item = if output_kind == "image" {
      CodemodeOutputItem::Image {
        data: text_of(&b)?,
        mime_type: text_of(&c)?,
      }
    } else if output_kind == "console" {
      CodemodeOutputItem::Text {
        text: text_of(&b)?,
        origin: TextOrigin::Console,
      }
    } else if output_kind == "text" {
      CodemodeOutputItem::Text {
        text: text_of(&b)?,
        origin: TextOrigin::Script,
      }
    } else {
      return Err(BridgeDecodeError::UnknownOutputKind);
    };
    Ok(VmMessage::Output(item))
  } else if kind == Some("done") {
    let during = Some((
      counters.current.load(Ordering::SeqCst),
      counters.issued.load(Ordering::SeqCst),
    ));
    let outcome = {
      let Some(ok) = a.as_bool() else {
        return Err(BridgeDecodeError::NoOkFlag);
      };
      if ok {
        VmDoneOutcome::Completed {
          value: optional_text(&b)?,
          writes: text_of(&c)?,
        }
      } else {
        VmDoneOutcome::Failed {
          error: text_of(&b)?,
        }
      }
    };
    Ok(VmMessage::Done(VmDone { outcome, during }))
  } else {
    Err(BridgeDecodeError::UnknownKind)
  }
}

fn drain(vm: &Vm, stop: &AtomicBool) -> Result<(), VmError> {
  vm.context.with(|ctx| {
    ctx.drain_jobs().map_err(|_| {
      if stop.load(Ordering::SeqCst) {
        VmError::Interrupted
      } else {
        VmError::PromiseJob
      }
    })?;
    let api = restore(&ctx, &vm.api)?;
    call_api::<_, Value>(&ctx, &api, "stalled", ()).map(drop)
  })
}

fn apply(vm: &Vm, delivery: VmDelivery, stop: &AtomicBool) -> Result<(), VmError> {
  vm.context.with(|ctx| {
    let api = restore(&ctx, &vm.api)?;
    call_api::<_, Value>(&ctx, &api, "setNow", (delivery.now,))?;
    call_api::<_, Value>(
      &ctx,
      &api,
      "settle",
      (
        #[expect(clippy::cast_precision_loss, reason = "call IDs are small integers")]
        {
          delivery.id as f64
        },
        delivery.ok,
        delivery.payload,
        delivery.properties,
      ),
    )
    .map(drop)
  })?;
  drain(vm, stop)
}

fn serve(
  vm: &Vm,
  post: &UnboundedSender<VmMessage>,
  commands: &Receiver<VmCommand>,
  stop: &AtomicBool,
  counters: &Counters,
) {
  let mut next_seq: u64 = 1;
  let mut early: BTreeMap<u64, VmDelivery> = BTreeMap::new();
  while let Ok(VmCommand::Deliver(delivery)) = commands.recv() {
    if delivery.seq < next_seq {
      let error = VmError::OutOfOrder {
        id: delivery.id,
        seq: delivery.seq,
        expected: next_seq,
      };
      return crash(post, commands, &error);
    }
    early.insert(delivery.seq, delivery);
    while let Some(next) = early.remove(&next_seq) {
      counters.current.store(next_seq, Ordering::SeqCst);
      if let Err(error) = apply(vm, next, stop) {
        return crash(post, commands, &error);
      }
      let _ = post.send(VmMessage::Idle {
        seq: next_seq,
        issued: counters.issued.load(Ordering::SeqCst),
      });
      next_seq += 1;
    }
  }
}

fn crash(post: &UnboundedSender<VmMessage>, commands: &Receiver<VmCommand>, error: &VmError) {
  let _ = post.send(VmMessage::Crash {
    message: error.to_string(),
  });
  while let Ok(VmCommand::Deliver(_)) = commands.recv() {}
}
