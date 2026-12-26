//! 原版交互控制台的 Rust 实现。Rhai 脚本仅通过显式注册的操作访问当前总线。
//! 不向脚本暴露文件、进程或设备句柄；调度任务在会话结束或遇到错误时取消。
use super::*;
use dronecan_gui_tool::wire::Frame as Can;
use rhai::{AST, Dynamic, INT, ImmutableString, Map};
use std::{cell::RefCell, rc::Rc};

enum Command {
    Print(String),
    Send(String, Option<INT>, Map, INT),
    Raw(INT, Vec<INT>, bool, bool),
    Watch(String, String, bool),
    Timer(INT, INT, String),
    Stop(INT),
}
enum JobKind {
    Timer {
        when: f64,
        interval: f64,
        remaining: i64,
    },
    Watch {
        ty: String,
        serve: bool,
    },
    Answer {
        service: u16,
        source: u8,
        tid: u8,
        deadline: f64,
    },
}
struct Job {
    id: u64,
    kind: JobKind,
    program: AST,
}
pub(super) struct Console {
    pub open: bool,
    allow: bool,
    engine: Engine,
    scope: Scope<'static>,
    queue: Rc<RefCell<Vec<Command>>>,
    jobs: Vec<Job>,
    seq: u64,
    script: String,
    lines: VecDeque<String>,
    help: bool,
    history: Vec<String>,
    history_at: usize,
}

const GUIDE: &str = r##"Rhai 脚本 · Ctrl+Enter 运行
nodes                       // 节点快照、local_id、now
print_yaml(nodes)
subscribe("uavcan.equipment.esc.Status", "print(msg.rpm)")
subscribe("341")            // 按类型号订阅
defer(500, "print(now)")    // 毫秒
periodic(1000, 5, "print(now)")
stop(1)                     // 任务号，stop(0) 全停
// 发送需先设置本地节点 ID，并显式启用本窗口发送。
request("uavcan.protocol.GetNodeInfo", 51, #{})
broadcast("uavcan.protocol.debug.KeyValue", #{key:"test",value:1.0})
serve("uavcan.protocol.GetTransportStats", "#{transfers_tx:0,transfers_rx:0,transfer_errors:0,can_iface_stats:[]}")
can_send(0x123, [1,2], false, false)
// 第三参数为扩展帧，第四参数为 CAN FD。回调可用 msg、src、tid、now。
// request 与 broadcast 可追加优先级参数。定时或订阅任务上限 64。
"##;

fn queue(q: &RefCell<Vec<Command>>, cmd: Command) {
    let mut jobs = q.borrow_mut();
    if jobs.len() < 100 {
        jobs.push(cmd);
    }
}
impl Default for Console {
    fn default() -> Self {
        let mut engine = analyzer::engine();
        engine.set_max_variables(256);
        let shared = Rc::new(RefCell::new(Vec::new()));
        let q = shared.clone();
        engine.on_print(move |s| queue(&q, Command::Print(s.to_string())));
        let q = shared.clone();
        engine.register_fn("print_yaml", move |v: Dynamic| {
            queue(
                &q,
                Command::Print(
                    rhai::serde::from_dynamic::<Value>(&v)
                        .map_or_else(|e| e.to_string(), |v| yaml(&v)),
                ),
            );
        });
        for name in ["subscribe", "serve"] {
            let q = shared.clone();
            engine.register_fn(
                name,
                move |t: ImmutableString, callback: ImmutableString| {
                    queue(
                        &q,
                        Command::Watch(t.into(), callback.into(), name == "serve"),
                    )
                },
            );
        }
        let q = shared.clone();
        engine.register_fn("subscribe", move |t: ImmutableString| {
            queue(
                &q,
                Command::Watch(t.into(), "print_yaml(msg)".into(), false),
            )
        });
        let q = shared.clone();
        engine.register_fn(
            "periodic",
            move |ms: INT, n: INT, callback: ImmutableString| {
                queue(&q, Command::Timer(ms, n, callback.into()))
            },
        );
        let q = shared.clone();
        engine.register_fn("defer", move |ms: INT, callback: ImmutableString| {
            queue(&q, Command::Timer(ms, 1, callback.into()))
        });
        let q = shared.clone();
        engine.register_fn("stop", move |id: INT| queue(&q, Command::Stop(id)));
        let q = shared.clone();
        engine.register_fn("request", move |t: ImmutableString, id: INT, obj: Map| {
            queue(&q, Command::Send(t.into(), Some(id), obj, 20))
        });
        let q = shared.clone();
        engine.register_fn(
            "request",
            move |t: ImmutableString, id: INT, obj: Map, p: INT| {
                queue(&q, Command::Send(t.into(), Some(id), obj, p))
            },
        );
        let q = shared.clone();
        engine.register_fn("broadcast", move |t: ImmutableString, obj: Map| {
            queue(&q, Command::Send(t.into(), None, obj, 20))
        });
        let q = shared.clone();
        engine.register_fn("broadcast", move |t: ImmutableString, obj: Map, p: INT| {
            queue(&q, Command::Send(t.into(), None, obj, p))
        });
        let q = shared.clone();
        engine.register_fn(
            "can_send",
            move |id: INT, b: rhai::Array, ext: bool, fd: bool| {
                let data = b.iter().map(|d| d.as_int().unwrap_or(-1)).collect();
                queue(&q, Command::Raw(id, data, ext, fd));
            },
        );
        Self {
            open: false,
            allow: false,
            scope: Scope::new(),
            queue: shared,
            engine,
            jobs: Vec::new(),
            seq: 0,
            script: "print_yaml(nodes)".into(),
            lines: Default::default(),
            help: true,
            history: vec![],
            history_at: 0,
        }
    }
}
fn typed(name: &str, service: bool) -> Result<u16, String> {
    let types = dsdl::list();
    let mut matches = types.iter().filter(|i| {
        i.service == service
            && i.id.is_some_and(|id| {
                name == id.to_string() || i.name == name || i.name.ends_with(&format!(".{name}"))
            })
    });
    let Some(ty) = matches.next() else {
        return Err(format!("未知类型 {name}"));
    };
    if matches.next().is_some() {
        return Err("请输入完整命名空间".into());
    }
    Ok(ty.id.unwrap())
}
impl Console {
    fn line(&mut self, s: impl Into<String>) {
        if self.lines.len() >= 300 {
            self.lines.pop_front();
        }
        self.lines.push_back(s.into().chars().take(8192).collect());
    }
    fn permit(&self, m: &Monitor) -> Result<u8, String> {
        m.local
            .filter(|_| self.allow)
            .ok_or_else(|| "发送已锁定。请在真实连接中设置本地节点 ID 并启用控制台发送".into())
    }
    fn job(&mut self, kind: JobKind, script: &str) -> Result<(), String> {
        if self.jobs.len() >= 64 {
            return Err("任务数已达上限".into());
        }
        let program = self.engine.compile(script).map_err(|e| e.to_string())?;
        self.seq += 1;
        self.jobs.push(Job {
            id: self.seq,
            kind,
            program,
        });
        self.line(format!("任务 #{} 已创建", self.seq));
        Ok(())
    }
    fn command(&mut self, m: &mut Monitor, cmd: Command) -> Result<(), String> {
        match cmd {
            Command::Print(s) => self.line(s),
            Command::Stop(n) => {
                self.jobs.retain(|j| n > 0 && j.id != n as u64);
                self.line(format!("剩余 {} 个任务", self.jobs.len()));
            }
            Command::Timer(ms, n, src) => {
                if !(10..=86400000).contains(&ms) || n < 0 {
                    return Err("定时间隔范围 10 到 86400000 毫秒，次数 0 表示持续".into());
                }
                let interval = ms as f64 / 1000.;
                self.job(
                    JobKind::Timer {
                        when: m.now + interval,
                        interval,
                        remaining: n,
                    },
                    &src,
                )?;
            }
            Command::Watch(t, src, serve) => {
                let id = typed(&t, serve)?;
                if serve {
                    self.permit(m)?;
                    if matches!(id, 1 | 45 | 48) {
                        return Err("该服务由内置节点或文件服务处理".into());
                    }
                    if self.jobs.iter().any(
                        |j| matches!(&j.kind,JobKind::Watch{ty,serve:true} if *ty==id.to_string()),
                    ) {
                        return Err("该服务已注册".into());
                    }
                }
                self.job(
                    JobKind::Watch {
                        ty: id.to_string(),
                        serve,
                    },
                    &src,
                )?;
            }
            Command::Raw(id, b, extended, fd) => {
                self.permit(m)?;
                if !(0..=0x1fff_ffff).contains(&id) || b.iter().any(|n| !(0..=255).contains(n)) {
                    return Err("标识符或字节越界".into());
                }
                let f = Can {
                    id: id as u32,
                    data: b.into_iter().map(|n| n as u8).collect(),
                    extended,
                    fd,
                };
                if !f.valid() || fd && !m.fd {
                    return Err("无效帧长度、标识符或未开启 CAN FD".into());
                }
                m.pending.push(f);
            }
            Command::Send(name, target, obj, p) => {
                let local = self.permit(m)?;
                if target.is_some_and(|n| !(1..=127).contains(&n) || n == local as i64)
                    || !(0..=31).contains(&p)
                {
                    return Err("目标节点或优先级无效".into());
                }
                let kind = typed(&name, target.is_some())?;
                let h = Header {
                    source: local,
                    kind,
                    dest: target.map(|n| n as u8),
                    priority: p as u8,
                    request: target.is_some(),
                };
                let v = rhai::serde::from_dynamic(&Dynamic::from_map(obj))
                    .map_err(|e| e.to_string())?;
                let b = dsdl::encode(h, &v)?;
                if target.is_some() && self.jobs.len() >= 64 {
                    return Err("等待队列已满".into());
                }
                let tid = m.queue(h, &b);
                if let Some(source) = h.dest {
                    self.job(
                        JobKind::Answer {
                            service: kind,
                            source,
                            tid,
                            deadline: m.now + 1.,
                        },
                        "print_yaml(msg)",
                    )?;
                }
            }
        }
        Ok(())
    }
    fn flush(&mut self, m: &mut Monitor) {
        let actions = std::mem::take(&mut *self.queue.borrow_mut());
        for action in actions {
            if let Err(e) = self.command(m, action) {
                self.line(format!("错误 · {e}"));
                break;
            }
        }
    }
    fn eval(&mut self, m: &mut Monitor) {
        self.scope
            .set_or_push("local_id", m.local.unwrap_or(0) as i64);
        self.scope.set_or_push("now", m.now);
        let nodes=m.nodes.values().map(|n|serde_json::json!({"id":n.id,"name":n.name,"uptime_sec":n.uptime,"mode":n.mode,"health":n.health,"online":n.online(m.now)})).collect::<Vec<_>>();
        self.scope
            .set_or_push("nodes", rhai::serde::to_dynamic(nodes).unwrap_or_default());
        self.line(format!("> {}", self.script));
        self.history.push(self.script.clone());
        if self.history.len() > 100 {
            self.history.remove(0);
        }
        self.history_at = self.history.len();
        match self
            .engine
            .eval_with_scope::<Dynamic>(&mut self.scope, &self.script)
        {
            Ok(v) => {
                self.flush(m);
                if !v.is_unit() {
                    self.line(format!("{v:?}"));
                }
            }
            Err(e) => {
                self.queue.borrow_mut().clear();
                self.line(format!("错误 · {e}"));
            }
        }
    }
    fn run_job(&mut self, m: &mut Monitor, id: u64, program: &AST, row: Option<&Row>, serve: bool) {
        let result = (|| -> Result<(), String> {
            let mut scope = self.scope.clone();
            scope.set_or_push("now", m.now);
            if let Some(row) = row {
                let v = dsdl::decode(row.h, &row.payload)?;
                scope.set_or_push(
                    "msg",
                    rhai::serde::to_dynamic(v).map_err(|e| e.to_string())?,
                );
                scope.set_or_push("src", row.h.source as i64);
                scope.set_or_push("tid", row.tid as i64);
            }
            let v = self
                .engine
                .eval_ast_with_scope::<Dynamic>(&mut scope, program)
                .map_err(|e| e.to_string())?;
            if let Some(r) = row.filter(|_| serve) {
                let h = Header::service(
                    self.permit(m)?,
                    r.h.source,
                    r.h.kind as u8,
                    false,
                    r.h.priority,
                );
                let b = dsdl::encode(
                    h,
                    &rhai::serde::from_dynamic(&v).map_err(|e| e.to_string())?,
                )?;
                m.respond(h, r.tid, &b);
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.jobs.retain(|j| j.id != id);
            self.queue.borrow_mut().clear();
            self.line(format!("任务 #{id} 停止 · {e}"));
        } else {
            self.flush(m);
        }
    }
    pub(super) fn observe(&mut self, m: &mut Monitor, row: &Row) {
        if row.tx || self.jobs.is_empty() {
            return;
        }
        let mut run = Vec::new();
        self.jobs.retain(|j| {
            let (matched, serve, once) = match &j.kind {
                JobKind::Watch { ty, serve } => (
                    row.h.kind.to_string() == *ty
                        && if *serve {
                            row.h.request && row.h.dest == m.local && m.local.is_some()
                        } else {
                            row.h.dest.is_none()
                        },
                    *serve,
                    false,
                ),
                JobKind::Answer {
                    service,
                    source,
                    tid,
                    ..
                } => (
                    row.h.dest == m.local
                        && !row.h.request
                        && row.h.kind == *service
                        && row.h.source == *source
                        && row.tid == *tid,
                    false,
                    true,
                ),
                _ => return true,
            };
            if matched {
                run.push((j.id, j.program.clone(), serve));
            }
            !(matched && once)
        });
        for (id, prog, serve) in run {
            self.run_job(m, id, &prog, Some(row), serve);
        }
    }
    pub(super) fn tick(&mut self, m: &mut Monitor) {
        let mut run = Vec::new();
        let mut timeout = Vec::new();
        self.jobs.retain_mut(|j| match &mut j.kind {
            JobKind::Timer {
                when,
                interval,
                remaining,
            } if *when <= m.now => {
                run.push((j.id, j.program.clone()));
                *when = m.now + *interval;
                if *remaining == 0 {
                    return true;
                }
                *remaining -= 1;
                *remaining > 0
            }
            JobKind::Answer { deadline, .. } if *deadline < m.now => {
                timeout.push(j.id);
                false
            }
            _ => true,
        });
        for id in timeout {
            self.line(format!("任务 #{id} 请求超时"));
        }
        for (id, prog) in run {
            self.run_job(m, id, &prog, None, false);
        }
    }
    pub(super) fn show(&mut self, ctx: &Context, m: &mut Monitor) {
        if !self.open {
            return;
        }
        let mut open = true;
        Window::new("交互控制台 · Rhai")
            .open(&mut open)
            .default_size([810., 520.])
            .min_width(540.)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(&mut self.help, "命令示例");
                    if ui.button("清屏").clicked() {
                        self.lines.clear();
                    }
                    if ui
                        .button(format!("停止全部任务 ({})", self.jobs.len()))
                        .clicked()
                    {
                        self.jobs.clear();
                    }
                    if ui
                        .add_enabled(
                            m.local.is_some(),
                            Checkbox::new(&mut self.allow, "允许脚本向当前总线发送"),
                        )
                        .changed()
                    {
                        self.jobs.clear();
                    }
                });
                if self.help {
                    ScrollArea::both()
                        .id_salt("help")
                        .max_height(132.)
                        .show(ui, |ui| {
                            ui.monospace(GUIDE);
                        });
                }
                let height = (ui.available_height() - 162.).max(120.);
                Frame::new()
                    .fill(INK)
                    .inner_margin(10)
                    .corner_radius(7)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt("console")
                            .max_height(height)
                            .auto_shrink([false; 2])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for item in &self.lines {
                                    let c = if item.starts_with("错误") {
                                        Color32::LIGHT_RED
                                    } else if item.starts_with('>') {
                                        Color32::LIGHT_GREEN
                                    } else {
                                        WHITE
                                    };
                                    ui.label(RichText::new(item).monospace().color(c));
                                }
                            });
                    });
                let res = ui.add(
                    TextEdit::multiline(&mut self.script)
                        .code_editor()
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.button("运行  Ctrl+Enter").clicked()
                        || (res.has_focus()
                            && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)))
                    {
                        self.eval(m);
                    }
                    if ui.button("上一条").clicked() && !self.history.is_empty() {
                        self.history_at = self.history_at.saturating_sub(1);
                        self.script = self.history[self.history_at].clone();
                    }
                    if ui.button("下一条").clicked() && self.history_at + 1 < self.history.len()
                    {
                        self.history_at += 1;
                        self.script = self.history[self.history_at].clone();
                    }
                    if file_action(ui, "加载脚本").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Rhai", &["rhai"])
                            .pick_file()
                    {
                        match std::fs::read_to_string(path) {
                            Ok(s) => self.script = s,
                            Err(e) => self.line(e.to_string()),
                        }
                    }
                    if file_action(ui, "保存脚本").clicked()
                        && let Err(e) = save_text("console.rhai", &self.script)
                    {
                        self.line(e);
                    }
                });
            });
        if !open {
            self.open = false;
            self.allow = false;
            self.jobs.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripting_uses_same_protocol_and_honors_output_lock() {
        let mut c = Console::default();
        let mut m = Monitor::default();
        assert!(m.activate(127));
        c.script = r#"broadcast("uavcan.protocol.debug.KeyValue", #{key:"test",value:1.0})"#.into();
        c.eval(&mut m);
        assert!(m.pending.is_empty());
        c.allow = true;
        c.eval(&mut m);
        assert_eq!(m.pending.len(), 2, "{:?}", c.lines);
        assert_eq!(Header::from_id(m.pending[0].id).kind, 16370);
        c.script = r#"request("GetNodeInfo", 51, #{})"#.into();
        c.eval(&mut m);
        assert_eq!(m.pending.last().unwrap().id, 0x1401b3ff);
        assert_eq!(c.jobs.len(), 1);
        m.now = 2.;
        c.tick(&mut m);
        assert!(c.jobs.is_empty());
    }
    #[test]
    fn timers_watch_and_service_use_offline_rows() {
        let mut m = Monitor::default();
        m.activate(127);
        let mut c = Console {
            allow: true,
            ..Default::default()
        };
        c.script =
            r#"periodic(100, 2, "print(now)"); subscribe("341", "print(msg.uptime_sec)")"#.into();
        c.eval(&mut m);
        assert_eq!(c.jobs.len(), 2, "{:?}", c.lines);
        m.now = 0.11;
        c.tick(&mut m);
        m.now = 0.25;
        c.tick(&mut m);
        assert_eq!(c.jobs.len(), 1);
        let mut row = Row {
            t: 0.3,
            tx: false,
            h: Header::from_id(0x14015533),
            tid: 5,
            summary: String::new(),
            payload: vec![4, 0, 0, 0, 0, 0, 0],
        };
        c.observe(&mut m, &row);
        assert_eq!(c.lines.back().unwrap(), "4");
        c.script = "serve(\"GetTransportStats\", \"#{}\")".into();
        c.eval(&mut m);
        row.h = Header::service(51, 127, 4, true, 22);
        row.payload.clear();
        c.observe(&mut m, &row);
        assert_eq!(m.pending.len(), 3, "{:?}", c.lines);
        assert_eq!(
            Header::from_id(m.pending[0].id),
            Header::service(127, 51, 4, false, 22)
        );
        c.script = "stop(0)".into();
        c.eval(&mut m);
        assert!(c.jobs.is_empty());
    }
}
