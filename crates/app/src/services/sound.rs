//! Agent-run 结束提示音 —— PF 原创「暖木琴」双音（A4→E5）。
//!
//! 刻意区别于 pi-web 的 C5+E5 纯正弦 chime（`hooks/useAudio.ts`）：这里音区更低、
//! 音程是纯五度（440 → 659.25 Hz），音色用加法合成模拟木琴——基频之外叠一个
//! 四次泛音（×4，横梁振动的非谐近似），泛音衰减远快于基频（0.12 s vs 0.4 s），
//! 听感厚实温和、不打扰。两音相隔 0.16 s 触发，基频包络 5 ms 线性淡入后指数
//! 衰减到 0.001。Rust 侧合成 16-bit PCM WAV，Windows 用
//! `PlaySoundW(SND_MEMORY)` 播放，不依赖任何音频资源文件。
//!
//! 候选试听稿见 `tmp/sound/gen.js`（A 钟声 / B 玻璃琶音 / C 本实现，用户选 C）。
//!
//! 两个变体（2026-12-06 用户令）：**完整双音** = 原收工音（会话彻底无后台
//! 任务时轮终响）；**首拍单音** = 只取双音的第一拍（A4，0.4 s）——
//! 【agent空闲】短促音，agent 停了但本会话仍有后台任务/子代理在跑时响，
//! 提示「还有活没干完」。

/// 采样率（Hz）。Web Audio 默认 44100，沿用之。
const SAMPLE_RATE: u32 = 44_100;
/// 两个音的频率（Hz）：A4 与 E5（纯五度）。
const TONE_FREQS: [f64; 2] = [440.0, 659.25];
/// 第二个音相对第一个音的延迟（秒）。
const TONE_OFFSET: f64 = 0.16;
/// 加法合成的泛音倍数：基频 + 四次泛音（木琴音色近似）。
const PARTIALS: [f64; 2] = [1.0, 4.0];
/// 各泛音峰值增益。
const PARTIAL_GAINS: [f64; 2] = [0.22, 0.077];
/// 各泛音从峰值指数衰减到 [`TAIL_GAIN`] 的时长（秒）——泛音衰减更快才有
/// 木琴的「木」感，与基频共用包络会像纯弦乐。
const PARTIAL_DECAYS: [f64; 2] = [0.4, 0.12];
/// 线性淡入时长（秒）。
const ATTACK: f64 = 0.005;
/// 衰减终点增益（对齐 Web Audio 惯例的 0.001，非 0，避免指数曲线除零）。
const TAIL_GAIN: f64 = 0.001;

/// 单个泛音的包络：0 → 1.0 线性淡入，再指数衰减到 [`TAIL_GAIN`]，`len` 之后硬切 0。
fn envelope(t: f64, len: f64) -> f64 {
    if t < 0.0 {
        return 0.0;
    }
    if t < ATTACK {
        return t / ATTACK;
    }
    if t < len {
        // exponentialRamp 口径：t=ATTACK 时为 1.0，t=len 时为 TAIL_GAIN。
        let decay = (len - ATTACK).max(1e-9);
        return TAIL_GAIN.powf((t - ATTACK) / decay);
    }
    0.0
}

/// 总时长（秒）：第二个音开始时刻 + 最长泛音衰减时长。
fn total_duration() -> f64 {
    TONE_OFFSET + PARTIAL_DECAYS.iter().copied().fold(0.0_f64, f64::max)
}

/// 首拍单音的时长（秒）：只有第一音，最长泛音衰减到头即止。
fn idle_duration() -> f64 {
    PARTIAL_DECAYS.iter().copied().fold(0.0_f64, f64::max)
}

/// 合成暖木琴提示音，返回 16-bit PCM mono WAV 字节。`full` = 双音收工音；
/// 否则只合成第一拍（A4 单音，[`idle_chime_wav`] 的全部内容）。
fn chime_wav(full: bool) -> Vec<u8> {
    let total = if full {
        total_duration()
    } else {
        idle_duration()
    };
    let frames = (SAMPLE_RATE as f64 * total).ceil() as usize;
    let data_len = frames * 2; // mono / 16-bit

    let mut samples = Vec::with_capacity(frames);
    for n in 0..frames {
        let t = n as f64 / SAMPLE_RATE as f64;
        let mut v = 0.0;
        for (i, &freq) in TONE_FREQS.iter().take(if full { 2 } else { 1 }).enumerate() {
            let local = t - i as f64 * TONE_OFFSET;
            if local < 0.0 {
                continue;
            }
            for (p, &mult) in PARTIALS.iter().enumerate() {
                v += PARTIAL_GAINS[p]
                    * envelope(local, PARTIAL_DECAYS[p])
                    * (2.0 * std::f64::consts::PI * freq * mult * local).sin();
            }
        }
        let pcm = (v.clamp(-1.0, 1.0) * i16::MAX as f64).round() as i16;
        samples.extend_from_slice(&pcm.to_le_bytes());
    }

    let mut wav = Vec::with_capacity(44 + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    wav.extend_from_slice(&samples);
    wav
}

/// 合成完整暖木琴双音（收工音），16-bit PCM mono WAV 字节。生产路径走
/// [`leaked_wav`] 直取缓存，本入口供测试与试听用。
#[cfg(test)]
pub fn done_chime_wav() -> Vec<u8> {
    chime_wav(true)
}

/// 合成【agent空闲】短促首拍（只取双音的第一音 A4），WAV 字节。
#[cfg(test)]
pub fn idle_chime_wav() -> Vec<u8> {
    chime_wav(false)
}

/// 内存中的 WAV 按变体各留一份常驻副本（SND_ASYNC 要求播放期间内存有效，
/// 只合成一次）。`full` = 双音收工音，否则首拍单音。
#[cfg(windows)]
fn leaked_wav(full: bool) -> &'static [u8] {
    use std::sync::OnceLock;
    static FULL: OnceLock<&'static [u8]> = OnceLock::new();
    static IDLE: OnceLock<&'static [u8]> = OnceLock::new();
    let slot = if full { &FULL } else { &IDLE };
    slot.get_or_init(|| Box::leak(chime_wav(full).into_boxed_slice()))
}

/// 播放一个提示音变体；非 Windows 平台为 no-op。
fn play_variant(full: bool) {
    #[cfg(windows)]
    {
        // SND_MEMORY 下 pszSound 被解释为指向内存中 WAV 数据的指针。
        const SND_ASYNC: u32 = 0x0001;
        const SND_NODEFAULT: u32 = 0x0002;
        const SND_MEMORY: u32 = 0x0004;
        let bytes = leaked_wav(full);
        unsafe {
            #[link(name = "winmm")]
            unsafe extern "system" {
                fn PlaySoundW(
                    psz_sound: *const u16,
                    hmod: *mut core::ffi::c_void,
                    fdw_sound: u32,
                ) -> i32;
            }
            PlaySoundW(
                bytes.as_ptr() as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
    #[cfg(not(windows))]
    {
        // 其他平台暂无内置播放器，保持 no-op（与旧 MessageBeep 实现一致）。
        let _ = full;
    }
}

/// 播放 agent-run 结束提示音（暖木琴双音收工音）；非 Windows 平台为 no-op。
pub fn play_notify_sound() {
    play_variant(true);
}

/// 播放【agent空闲】短促首拍（agent 停了但后台任务/子代理还在跑）；
/// 非 Windows 平台为 no-op。
pub fn play_idle_sound() {
    play_variant(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let w = done_chime_wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..12], b"WAVE");
        assert_eq!(&w[12..16], b"fmt ");
        assert_eq!(&w[36..40], b"data");
        // fmt: PCM(1) / mono(1) / 44100 / byte rate / block align / 16 bit
        assert_eq!(u16::from_le_bytes([w[20], w[21]]), 1);
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1);
        assert_eq!(
            u32::from_le_bytes([w[24], w[25], w[26], w[27]]),
            SAMPLE_RATE
        );
        assert_eq!(u16::from_le_bytes([w[34], w[35]]), 16);
        let data_len = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
        assert_eq!(w.len(), 44 + data_len);
        assert!(w.len() > 44);
    }

    #[test]
    fn duration_is_0_56_seconds() {
        // 0.16s 音间隔 + 0.4s 最长泛音衰减 = 0.56s
        assert!((total_duration() - 0.56).abs() < 1e-9);
        let w = done_chime_wav();
        let frames = (w.len() - 44) / 2;
        let secs = frames as f64 / SAMPLE_RATE as f64;
        assert!((secs - 0.56).abs() < 0.001, "got {secs}");
    }

    #[test]
    fn envelope_fades_and_stops() {
        let len = PARTIAL_DECAYS[0];
        assert_eq!(envelope(0.0, len), 0.0);
        assert!((envelope(ATTACK, len) - 1.0).abs() < 1e-12);
        // 指数段在 len 处收敛到 TAIL_GAIN，之后硬切到 0
        assert!((envelope(len - 1e-6, len) - TAIL_GAIN).abs() < 1e-6);
        assert_eq!(envelope(len, len), 0.0);
        assert_eq!(envelope(len + 0.1, len), 0.0);
        // 线性淡入中点
        assert!((envelope(ATTACK / 2.0, len) - 0.5).abs() < 1e-9);
        // 指数段单调下降
        let mut prev = f64::INFINITY;
        let mut t = ATTACK;
        while t < len {
            let e = envelope(t, len);
            assert!(e < prev, "envelope not decreasing at {t}");
            prev = e;
            t += 0.01;
        }
    }

    #[test]
    fn partials_decay_independently() {
        // 四次泛音 0.12s 已静音，同刻基频仍在响——「木」感的来源
        assert_eq!(envelope(0.13, PARTIAL_DECAYS[1]), 0.0);
        assert!(envelope(0.13, PARTIAL_DECAYS[0]) > 0.01);
    }

    #[test]
    fn idle_chime_is_exact_first_beat() {
        // 首拍单音与双音在**第二音启动（0.16s）之前**逐采样相同（同音色同包
        // 络）；第二音与首拍是重叠混音的，所以整段 0.4s 不可能与双音前缀
        // 相等。「拆开取前面一拍」= 只合成第一音，非截取混音前缀。
        let full = done_chime_wav();
        let idle = idle_chime_wav();
        let prefix = (SAMPLE_RATE as f64 * TONE_OFFSET) as usize;
        assert_eq!(&full[44..44 + prefix * 2], &idle[44..44 + prefix * 2]);
        // 时长：单音 0.4s，严格短于双音 0.56s
        let idle_frames = (idle.len() - 44) / 2;
        let secs = idle_frames as f64 / SAMPLE_RATE as f64;
        assert!((secs - 0.4).abs() < 0.001, "got {secs}");
    }

    #[test]
    fn idle_chime_has_no_second_tone() {
        // 0.17s 起双音里是第二音（E5），单音在第二音的启动点前已衰减到极小
        let w = idle_chime_wav();
        let pcm = |i: usize| -> f64 {
            let o = 44 + i * 2;
            i16::from_le_bytes([w[o], w[o + 1]]) as f64 / i16::MAX as f64
        };
        let n = (0.17 * SAMPLE_RATE as f64).round() as usize;
        let peak = (0..16).map(|k| pcm(n + k).abs()).fold(0.0, f64::max);
        assert!(
            peak < 0.05,
            "idle chime must not contain the 2nd tone: {peak}"
        );
    }

    #[test]
    fn contains_both_notes() {
        // 第二音（E5）在第一音（A4）之后启动，0.17s 附近不应静音
        let w = done_chime_wav();
        let pcm = |i: usize| -> f64 {
            let o = 44 + i * 2;
            i16::from_le_bytes([w[o], w[o + 1]]) as f64 / i16::MAX as f64
        };
        let at = |secs: f64| -> f64 {
            let n = (secs * SAMPLE_RATE as f64).round() as usize;
            (0..16).map(|k| pcm(n + k).abs()).fold(0.0, f64::max)
        };
        assert!(at(0.01) > 0.01, "first tone missing");
        assert!(at(0.17) > 0.01, "second tone missing");
    }
}
