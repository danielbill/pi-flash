//! Live multiplex probe (machine-dependent, guarded)：spawn 共车进程，
//! 走完 ready → ping → 双会话建实例 → 命令路由 → 未知 sid 防御 → 关实例
//! → 优雅退出的全链路。048 P1 验收探针，跑法：
//!   cargo test -p pi-link --test live_multiplex_probe -- --ignored --nocapture
//!
//! ⚠ 陷阱实录（048 P1 定位 2h）：等待端**禁用** `block_on(select_biased!{
//! rx.next(), Delay })` 形态——同进程 A/B 对照确认该形态会以某种方式令
//! 子进程 stdout 写端提前关闭（node 活着、stderr 正常、ready 永远收不
//! 到、reader 假 EOF），换成 `try_next()` + `thread::sleep` 轮询即全绿。
//!机理未明（疑 futures-timer Windows 实现与管道句柄的交互），后继改动
//! 本文件等待逻辑时若复发，先退回轮询形态。

use std::path::Path;
use std::time::{Duration, Instant};

use futures::StreamExt as _;

use pi_link::multiplex::{MultiplexEvent, spawn};
use pi_link::protocol::{Command, EnvelopeIn};

/// 从接收端等一个满足谓词的事件（带超时；其余事件打印留痕）。
/// 必须用 try_next 轮询——见文件头陷阱实录。
fn wait_for(
    rx: &mut futures::channel::mpsc::UnboundedReceiver<MultiplexEvent>,
    deadline: Instant,
    mut pred: impl FnMut(&EnvelopeIn) -> bool,
) -> Option<EnvelopeIn> {
    while Instant::now() < deadline {
        match rx.try_next() {
            Ok(Some(MultiplexEvent::Envelope(env))) => {
                if pred(&env) {
                    return Some(env);
                }
                eprintln!("  [ev] {env:?}");
            }
            Ok(Some(MultiplexEvent::Exited { code })) => {
                eprintln!("  [exited] code={code:?}");
                return None;
            }
            Ok(None) => return None,
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// 收尾等待（同轮询形态）。
fn wait_exit_or_close(
    rx: &mut futures::channel::mpsc::UnboundedReceiver<MultiplexEvent>,
    secs: u64,
) -> Option<MultiplexEvent> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        match rx.try_next() {
            Ok(Some(ev)) => return Some(ev),
            Ok(None) => return None,
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

#[test]
#[ignore]
fn probe_multiplex_two_sessions_one_process() {
    let cwd = std::env::current_dir().unwrap();
    let (session, mut rx) = spawn(&cwd).expect("spawn multiplex");
    eprintln!("spawned multiplex pid={}", session.id().unwrap_or(0));
    let deadline = Instant::now() + Duration::from_secs(90);

    // 1. ready
    let ready = wait_for(&mut rx, deadline, |env| {
        matches!(env, EnvelopeIn::Ready { .. })
    });
    if ready.is_none() {
        eprintln!("STDERR TAIL:\n{}", session.stderr_tail());
        panic!("no ready envelope");
    }
    eprintln!("ready ✓");

    // 2. ping → pong（同 id 回读）
    let ping_id = session.ping().unwrap();
    let pong = wait_for(
        &mut rx,
        deadline,
        |env| matches!(env, EnvelopeIn::Pong { id: Some(id) } if *id == ping_id),
    );
    assert!(pong.is_some(), "no pong");
    eprintln!("ping/pong ✓");

    // 3. 双会话建实例（cwd=临时目录，-ne 裸跑）
    let tmp = std::env::temp_dir().join("pf-multiplex-probe");
    std::fs::create_dir_all(&tmp).unwrap();
    let params = serde_json::json!({ "cwd": tmp.to_string_lossy(), "noExtensions": true });
    session.session_new("sess-a", &params).unwrap();
    let done_a = wait_for(
        &mut rx,
        deadline,
        |env| matches!(env, EnvelopeIn::SessionNewDone { sid, ok: true, .. } if sid == "sess-a"),
    );
    assert!(
        done_a.is_some(),
        "session_new sess-a not done: check stderr tail"
    );
    eprintln!("session_new sess-a ✓");

    // 4. sess-a 上 get_state → response success（信封内层 = 单会话 wire 形状）
    let id_a = session.send_cmd("sess-a", &Command::GetState).unwrap();
    let resp_a = wait_for(&mut rx, deadline, |env| match env {
        EnvelopeIn::Ev { sid, event } => match event {
            pi_link::protocol::Event::Response { id, success, .. } => {
                sid == "sess-a" && id.as_str() == id_a && *success
            }
            _ => false,
        },
        _ => false,
    });
    assert!(resp_a.is_some(), "get_state sess-a no success response");
    eprintln!("get_state sess-a ✓");

    // 5. sess-b 建实例 + get_state：同进程第二会话路由正确。
    //    048-P2c 竞态回归：session_new 后**不等 done 立即**发命令
    //    （复刻 app open 路径 spawn 一返回就发 GetMessages 的时序），
    //    修复前命中 mux 建会话窗（Controller.create 数秒）→ Unknown
    //    session 错回执；修复后 mux 暂存、建完按序放行。
    session.session_new("sess-b", &params).unwrap();
    let id_b = session.send_cmd("sess-b", &Command::GetState).unwrap();
    let mut done_b = false;
    let mut resp_b = false;
    let build_deadline = Instant::now() + Duration::from_secs(120);
    while (!done_b || !resp_b) && Instant::now() < build_deadline {
        let env = match rx.try_next() {
            Ok(Some(MultiplexEvent::Envelope(env))) => env,
            Ok(Some(MultiplexEvent::Exited { code })) => {
                eprintln!("  [exited] code={code:?}");
                break;
            }
            Ok(None) => break,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        match env {
            EnvelopeIn::SessionNewDone { sid, ok: true, .. } if sid == "sess-b" => {
                done_b = true;
            }
            EnvelopeIn::Ev { sid, event } => match event {
                pi_link::protocol::Event::Response { id, success, .. }
                    if sid == "sess-b" && id.as_str() == id_b =>
                {
                    assert!(
                        success,
                        "race-fix broken: get_state right after session_new got error \
                         (mux must defer commands while Controller.create is in flight)"
                    );
                    resp_b = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    assert!(done_b, "session_new sess-b not done");
    assert!(
        resp_b,
        "get_state sess-b no success response (race window dropped it)"
    );
    eprintln!("session_new + 竞态窗内 get_state sess-b ✓（暂存放行）");

    // 6. 未知 sid：回 error response（zed 口径丢弃 + PF 需要回执配对的折中）
    let id_g = session.send_cmd("ghost", &Command::GetState).unwrap();
    let ghost = wait_for(&mut rx, deadline, |env| match env {
        EnvelopeIn::Ev { sid, event } => match event {
            pi_link::protocol::Event::Response {
                id, success, error, ..
            } => sid == "ghost" && id.as_str() == id_g && !success && error.is_some(),
            _ => false,
        },
        _ => false,
    });
    assert!(ghost.is_some(), "unknown sid no error response");
    eprintln!("unknown sid 防御 ✓");

    // 7. 关 sess-a（进程应存活：sess-b 还在）
    session.session_close("sess-a").unwrap();
    let closed = wait_for(
        &mut rx,
        deadline,
        |env| matches!(env, EnvelopeIn::SessionClosed { sid, ok: true, .. } if sid == "sess-a"),
    );
    assert!(closed.is_some(), "session_close sess-a not ok");
    // 关后再发：未知 sid 错误（实例已不在）
    let id_a2 = session.send_cmd("sess-a", &Command::GetState).unwrap();
    let gone = wait_for(&mut rx, deadline, |env| match env {
        EnvelopeIn::Ev { sid, event } => match event {
            pi_link::protocol::Event::Response { id, success, .. } => {
                sid == "sess-a" && id.as_str() == id_a2 && !success
            }
            _ => false,
        },
        _ => false,
    });
    assert!(gone.is_some(), "closed session still answering");
    eprintln!("session_close ✓（进程存活、实例移除）");

    // 8. 优雅退出：shutdown → stdin EOF → 通道关（Exited 或通道关闭）
    session.shutdown().unwrap();
    match wait_exit_or_close(&mut rx, 20) {
        Some(MultiplexEvent::Exited { code }) => {
            assert_eq!(code, Some(0), "graceful shutdown exit code");
            eprintln!("shutdown → exited(0) ✓");
        }
        Some(MultiplexEvent::Envelope(env)) => panic!("envelope after shutdown: {env:?}"),
        None => eprintln!("shutdown → channel closed ✓"),
    }
    eprintln!("ALL PROBE STEPS PASSED");
}

/// 048 P2 验收探针：MultiplexPool 3 会话共 1 进程（单飞建连 + demux 路由
/// + 关实例进程存活）。WS 实测在任务管理器人工对账（验收表 3 会话 ≤ 320MB）。
#[test]
#[ignore]
fn probe_pool_three_sessions_one_process() {
    use std::sync::Arc;
    use std::thread;
    // 独立池键：池表是进程级单例，上一个探针 shutdown() 后 Ready(死会话) 仍留表，
    // 同键 pool_for 会拿到僵尸池（字母序 prewarm 先跑，本测试 12-09 起整集顺序跑必挂）。
    // key_envs 只参与哈希分池、不存不转给 mux，被注入 env 由 session_new 的 params.env 另传。
    let pool = Arc::new(
        pi_link::multiplex_pool::pool_for(
            &[],
            &[("PF_SESSION_TYPE".into(), "probe-three-sessions".into())],
        )
        .expect("pool_for"),
    );
    let tmp = std::env::temp_dir().join("pf-multiplex-pool-probe");
    std::fs::create_dir_all(&tmp).unwrap();
    let params = serde_json::json!({ "cwd": tmp.to_string_lossy(), "noExtensions": true });

    // 1. 并发三会话建连（单飞验证：ready pid 三方一致）
    let mut rxs = Vec::new();
    let mut handles = Vec::new();
    for sid in ["p-a", "p-b", "p-c"] {
        let pool = pool.clone();
        let params = params.clone();
        let sid = sid.to_string();
        handles.push(thread::spawn(move || {
            let rx = pool.session_new(&sid, &params).expect("pool session_new");
            (sid, rx)
        }));
    }
    let deadline = Instant::now() + Duration::from_secs(90);
    for h in handles {
        let (sid, mut rx) = h.join().unwrap();
        let done = wait_for(
            &mut rx,
            deadline,
            |env| matches!(env, EnvelopeIn::SessionNewDone { sid: s, ok: true, .. } if s == &sid),
        );
        assert!(done.is_some(), "pool session_new {sid} not done");
        rxs.push((sid, rx));
    }
    eprintln!("pool: 3 sessions concurrent session_new ✓（单飞合并 spawn）");

    // 2. ping 探活 + ready pid 一致性（同一进程铁证之一）
    pool.ping().expect("pool ping");
    eprintln!(
        "pool ping ✓（3 会话共 1 进程，session_count={}）",
        pool.session_count()
    );

    // 3. 每会话 get_state 成功（demux 路由正确 + 关实例后进程存活）
    for (sid, rx) in rxs.iter_mut() {
        let id = pool
            .send_cmd(sid, &Command::GetState)
            .expect("pool send_cmd");
        let resp = wait_for(rx, deadline, |env| match env {
            EnvelopeIn::Ev { sid: s, event } => match event {
                pi_link::protocol::Event::Response { id: i, success, .. } => {
                    s == sid && i.as_str() == id && *success
                }
                _ => false,
            },
            _ => false,
        });
        assert!(resp.is_some(), "pool get_state {sid} no success response");
    }
    eprintln!("pool get_state ×3 ✓（demux 按 sid 路由正确）");

    // 4. 关 p-a：进程存活（p-b get_state 仍成功）
    pool.session_close("p-a").expect("pool session_close");
    let closed = {
        let (_, rx) = rxs.iter_mut().find(|(s, _)| s == "p-a").unwrap();
        wait_for(
            rx,
            deadline,
            |env| matches!(env, EnvelopeIn::SessionClosed { sid: s, ok: true, .. } if s == "p-a"),
        )
    };
    assert!(closed.is_some(), "p-a close not ok");
    let id_b = pool
        .send_cmd("p-b", &Command::GetState)
        .expect("p-b send after close p-a");
    let resp_b = {
        let (_, rx) = rxs.iter_mut().find(|(s, _)| s == "p-b").unwrap();
        wait_for(rx, deadline, |env| match env {
            EnvelopeIn::Ev { sid: s, event } => match event {
                pi_link::protocol::Event::Response { id: i, success, .. } => {
                    s == "p-b" && i.as_str() == id_b && *success
                }
                _ => false,
            },
            _ => false,
        })
    };
    assert!(resp_b.is_some(), "p-b dead after closing p-a（不该发生）");
    eprintln!("pool session_close p-a ✓（进程存活，p-b 不受影响）");

    // 4b. 同 sid 重绑 = app 切工具档 / 换模型重绑的真实路径：旧实例在册
    //     → close + 等 demux 摘表 + 重建。回归锚：回执到达必须秒醒，不能
    //     撞满 session_new 的 2s 超时（2026-12-07 用户可感知卡顿真因）。
    let mut rx_a2 = pool
        .session_new("p-a", &params)
        .expect("rebind p-a (fresh)");
    assert!(
        wait_for(&mut rx_a2, deadline, |env| matches!(
            env,
            EnvelopeIn::SessionNewDone { sid: s, ok: true, .. } if s == "p-a"
        ))
        .is_some(),
        "rebind p-a (fresh) not done"
    );
    let t0 = Instant::now();
    let mut rx_a3 = pool
        .session_new("p-a", &params)
        .expect("rebind p-a (in-place)");
    let inplace = t0.elapsed();
    assert!(
        wait_for(&mut rx_a3, deadline, |env| matches!(
            env,
            EnvelopeIn::SessionNewDone { sid: s, ok: true, .. } if s == "p-a"
        ))
        .is_some(),
        "rebind p-a (in-place) not done"
    );
    assert!(
        inplace < Duration::from_millis(1500),
        "in-place rebind 撞满 close-wait 超时（回执未摘表回归）: {inplace:?}"
    );
    eprintln!("pool same-sid rebind ✓ {inplace:?}（关闭回执摘表，未撞 2s 超时）");

    // 5. 清理：整池 shutdown（验收 WS 在任务管理器人工对账）
    pool.shutdown();
    eprintln!("ALL POOL PROBE STEPS PASSED（3 会话共 1 进程）");
}

/// 深度预热探针（2026-12-10 打开加速二轮）：prewarm → `prewarm_done` 回执
/// （mux 侧耗时留痕）→ 预热没留会话 → 首个真实 session_new 落稳态 → 收车。
/// 清单只用内置扩展（不跑用户扩展的 factory，探针无副作用）；真实清单的
/// 分段数字见 docs/agents/pi-rpc.md「首个 session_new 慢的不是 node 启动」。
#[test]
#[ignore]
fn probe_pool_prewarm_deep_then_first_session() {
    // 独立池键（同上，两池探针互不共享单例池，顺序无关）。
    let pool = pi_link::multiplex_pool::pool_for(
        &[],
        &[("PF_SESSION_TYPE".into(), "probe-prewarm".into())],
    )
    .expect("pool_for");
    let tmp = std::env::temp_dir().join("pf-multiplex-pool-prewarm");
    std::fs::create_dir_all(&tmp).unwrap();
    let params = serde_json::json!({ "cwd": tmp.to_string_lossy(), "noExtensions": true });
    let deadline = Instant::now() + Duration::from_secs(120);

    // 1. 深度预热：进程拉起 + 回执（ok + mux 侧毫秒）
    let t0 = Instant::now();
    let (pid, ack) = pool
        .prewarm_deep_wait(&params, Duration::from_secs(90))
        .expect("prewarm_deep");
    let mux_ms = ack.expect("prewarm ack");
    eprintln!(
        "prewarm deep ✓ pid={pid} mux_ms={mux_ms} total={:?}",
        t0.elapsed()
    );

    // 2. 预热没建会话：进程里 0 个会话
    assert_eq!(pool.session_count(), 0, "深度预热不得留会话");

    // 3. 首个真实会话（一次性装载成本已在预热里付过）
    let mut rx = pool
        .session_new("warm-a", &params)
        .expect("pool session_new");
    let t1 = Instant::now();
    let done = wait_for(&mut rx, deadline, |env| {
        matches!(
            env,
            EnvelopeIn::SessionNewDone { sid: s, ok: true, .. } if s == "warm-a"
        )
    });
    assert!(done.is_some(), "session_new after prewarm not done");
    eprintln!("first session_new after prewarm ✓ {:?}", t1.elapsed());

    // 4. 清理
    pool.session_close("warm-a").unwrap();
    let closed = wait_for(&mut rx, deadline, |env| {
        matches!(
            env,
            EnvelopeIn::SessionClosed { sid: s, ok: true, .. } if s == "warm-a"
        )
    });
    assert!(closed.is_some(), "warm-a close not ok");
    pool.shutdown();
    eprintln!("ALL PREWARM PROBE STEPS PASSED");
}
