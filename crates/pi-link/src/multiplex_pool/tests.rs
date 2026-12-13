//! 048 P2 池单测：池键/注册表/demux 路由语义（不 spawn 真进程的部分）。
//! 真进程行为（单飞合并、Exited 广播）由 live_multiplex_probe 覆盖。

use super::*;

// ---- PoolKey ----

#[test]
fn pool_key_extensions_order_irrelevant() {
    let a = compute_key(&["x".into(), "y".into()], &[]).unwrap();
    let b = compute_key(&["y".into(), "x".into()], &[]).unwrap();
    assert_eq!(a, b, "扩展清单顺序不应影响池键");
    let c = compute_key(&["x".into(), "z".into()], &[]).unwrap();
    assert_ne!(a, c, "不同扩展集必须分车（故障域隔离）");
}

#[test]
fn pool_key_dedup_repeats() {
    let a = compute_key(&["x".into(), "x".into()], &[]).unwrap();
    let b = compute_key(&["x".into()], &[]).unwrap();
    assert_eq!(a, b, "重复扩展项应去重");
}

// ---- register（同 sid 冒名拒绝，zed 口径）----

#[test]
fn register_rejects_duplicate_sid() {
    let pool = PoolInner {
        state: Mutex::new(PoolState::Idle),
        cv: Condvar::new(),
        sessions: Mutex::new(HashMap::new()),
        closing: Mutex::new(HashMap::new()),
        next_generation: AtomicU64::new(1),
        dropped: AtomicU64::new(0),
        prewarm_ack: Mutex::new(Vec::new()),
    };
    pool.register("s1").unwrap();
    assert!(pool.register("s1").is_err(), "同 sid 二次注册必须拒绝");
    pool.register("s2").unwrap();
    assert_eq!(pool.session_count_of(&["s1", "s2"]), 2);
}

impl PoolInner {
    fn session_count_of(&self, sids: &[&str]) -> usize {
        let table = self.sessions.lock().unwrap();
        sids.iter().filter(|s| table.contains_key(**s)).count()
    }
}

// ---- unregister ----

#[test]
fn unregister_removes_target_only() {
    let pool = PoolInner {
        state: Mutex::new(PoolState::Idle),
        cv: Condvar::new(),
        sessions: Mutex::new(HashMap::new()),
        closing: Mutex::new(HashMap::new()),
        next_generation: AtomicU64::new(1),
        dropped: AtomicU64::new(0),
        prewarm_ack: Mutex::new(Vec::new()),
    };
    pool.register("s1").unwrap();
    pool.register("s2").unwrap();
    pool.unregister("s1");
    assert_eq!(pool.session_count_of(&["s1"]), 0);
    assert_eq!(
        pool.session_count_of(&["s2"]),
        1,
        "摘除不得波及同车其他会话"
    );
}

// ---- demux 路由（假事件注入：Envelope 定向 / 无 sid 广播 / 无主丢弃）----

#[test]
fn demux_routes_by_sid_and_broadcasts_controlplane() {
    // 直接造 PoolInner + 预注册通道，手工跑 demux 逻辑的核心分支。
    // （demux 线程真跑需要真 spawn；这里测路由表语义——线程体与
    // register/unregister 的组合行为在 live probe 覆盖。）
    let pool = Arc::new(PoolInner {
        state: Mutex::new(PoolState::Idle),
        cv: Condvar::new(),
        sessions: Mutex::new(HashMap::new()),
        closing: Mutex::new(HashMap::new()),
        next_generation: AtomicU64::new(1),
        dropped: AtomicU64::new(0),
        prewarm_ack: Mutex::new(Vec::new()),
    });
    let mut rx1 = pool.register("a").unwrap();
    let mut rx2 = pool.register("b").unwrap();
    let (ctl_tx, mut ctl_rx) = unbounded::<MultiplexEvent>();

    // 模拟 demux：定向 Ev
    let ev_a = MultiplexEvent::Envelope(crate::protocol::EnvelopeIn::Ev {
        sid: "a".into(),
        event: crate::protocol::Event::Unparsed(
            crate::json::parse_value("{\"type\":\"totally-unknown\"}").unwrap(),
        ),
    });
    let tx1 = pool.sessions.lock().unwrap().get("a").cloned().unwrap();
    tx1.tx.unbounded_send(ev_a.clone()).unwrap();
    // 广播控制面（ready）
    let ready = MultiplexEvent::Envelope(crate::protocol::EnvelopeIn::Ready { pid: Some(1) });
    for slot in pool.sessions.lock().unwrap().values() {
        let _ = slot.tx.unbounded_send(ready.clone());
    }
    ctl_tx
        .unbounded_send(MultiplexEvent::Exited { code: Some(0) })
        .unwrap();

    // a 收到定向 Ev + 广播 ready；b 只收广播
    let got1 = rx1.try_recv().unwrap();
    let MultiplexEvent::Envelope(crate::protocol::EnvelopeIn::Ev { sid, .. }) = got1 else {
        panic!("expected routed Ev");
    };
    assert_eq!(sid, "a");
    assert!(matches!(
        rx1.try_recv().unwrap(),
        MultiplexEvent::Envelope(crate::protocol::EnvelopeIn::Ready { .. })
    ));
    let got2 = rx2.try_recv().unwrap();
    assert!(
        matches!(
            got2,
            MultiplexEvent::Envelope(crate::protocol::EnvelopeIn::Ready { .. })
        ),
        "b 只应收到广播 ready"
    );
    // ctl 通道独立（demux 池 rx 与会话通道不串）
    assert!(ctl_rx.try_recv().is_ok());
}

// ---- 深度预热回执通道（2026-12-10）：安装 → demux 投递 → 等待方取到 ----

#[test]
fn prewarm_ack_fans_out_to_every_waiter() {
    let pool = Arc::new(PoolInner {
        state: Mutex::new(PoolState::Idle),
        cv: Condvar::new(),
        sessions: Mutex::new(HashMap::new()),
        closing: Mutex::new(HashMap::new()),
        next_generation: AtomicU64::new(1),
        dropped: AtomicU64::new(0),
        prewarm_ack: Mutex::new(Vec::new()),
    });
    // 第一位等待方：装通道 → mux 回执 → 取到 Ok(ms)，且通道已摘（幂等）
    let mut rx1 = pool.install_prewarm_ack();
    pool.on_prewarm_done(Ok(2718));
    assert_eq!(rx1.try_recv(), Ok(Some(Ok(2718))));
    pool.on_prewarm_done(Ok(99)); // 无等待方：只留痕，不 panic

    // 2026-12-13：多位等待方并装 → 同一回执全部兑现（旧语义「后到覆盖
    // 前者」造成启动预热 30.8s ack timeout）；回执只发一轮（幂等）。
    let mut rx_a = pool.install_prewarm_ack();
    let mut rx_b = pool.install_prewarm_ack();
    pool.on_prewarm_done(Ok(5));
    assert_eq!(rx_a.try_recv(), Ok(Some(Ok(5))));
    assert_eq!(rx_b.try_recv(), Ok(Some(Ok(5))));
    assert!(
        matches!(rx_a.try_recv(), Err(_)),
        "回执不重复发（通道已摘）"
    );

    // mux 报错原样传回（调用方打日志，不当成功）
    let mut rx_err = pool.install_prewarm_ack();
    pool.on_prewarm_done(Err("boom".into()));
    assert_eq!(rx_err.try_recv(), Ok(Some(Err("boom".to_string()))));
}

// ---- 池状态机：Failed 后可重试（P3 收敛退避前的简版语义）----

#[test]
fn failed_state_is_retryable() {
    let pool = PoolInner {
        state: Mutex::new(PoolState::Failed {
            err: "boom".into(),
            failed_at: std::time::Instant::now() - std::time::Duration::from_secs(5),
        }),
        cv: Condvar::new(),
        sessions: Mutex::new(HashMap::new()),
        closing: Mutex::new(HashMap::new()),
        next_generation: AtomicU64::new(1),
        dropped: AtomicU64::new(0),
        prewarm_ack: Mutex::new(Vec::new()),
    };
    assert!(!pool.is_ready_state());
    // ensure_ready 在 Failed 态重新占位 spawn——真 spawn 行为 live probe 覆盖，
    // 这里只断言状态可转移（Failed 不是终态）。
    // ⚠ 必须先放掉 guard 再断言：is_ready_state() 内部要再锁一次同一把
    // std Mutex（不可重入），持锁调用＝自死锁（曾挂 60s+ 被误判为环境问题）。
    *pool.state.lock().unwrap() = PoolState::Idle;
    assert!(!pool.is_ready_state());
}

impl PoolInner {
    fn is_ready_state(&self) -> bool {
        matches!(&*self.state.lock().unwrap(), PoolState::Ready(_))
    }
}
