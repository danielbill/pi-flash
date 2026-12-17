//! 061 语音输入（系统 Win+H）：检测当前系统是否提供 + SendInput 触发。
//! 只调用系统能力，不做自有识别；设计详见 docs/模块设计/061-语音输入.md
//! （版本矩阵与信号实测数据在设计文档检测节注释）。
//!
//! 检测 = 五信号投票 + 两附加（版本门/组件锚点/麦克风权限/在线识别开关/
//! 语言支持；N 版需 Media Feature Pack / PF 提权运行整链失效）。结果
//! OnceLock 缓存一次，禁止每帧刷新（浮条是 cloaked UWP 窗口，运行时
//! 探测不可靠，故只有静态信号）。
//!
//! 注入（send_win_h）：识别结果以键盘打进**发键那一刻的前台焦点**——
//! 调用方必须先把键盘焦点显式设回输入框并短延迟落稳再发本函数。
//! 提权运行时 UIPI 拦截注入（检测已把它判为不可用，双保险）。

use std::sync::OnceLock;

/// 检测结果快照（OnceLock 缓存）。
pub(crate) struct VoiceInputAvail {
    /// 五信号 + 附加全绿：输入面板露出 mic 钮
    pub available: bool,
    /// Win10 1709+（16299–19045）：旧听写 scratchpad，UI/体验降级
    pub win10_legacy: bool,
    /// 在线语音识别未开（软信号：按 Win+H 系统自弹 consent 引导，属预期，
    /// 不作为隐藏入口的门槛——见设计文档「入口与交互」）
    pub online_speech_off: bool,
}

pub(crate) fn detect() -> &'static VoiceInputAvail {
    static CACHE: OnceLock<VoiceInputAvail> = OnceLock::new();
    CACHE.get_or_init(detect_now)
}

// ---------------------------------------------------------------------------
// 平台门：非 Windows（含 CI/test 环境）恒不可用
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub(crate) fn send_win_h() {
    send_win_h_impl();
}

#[cfg(not(windows))]
pub(crate) fn send_win_h() {}

#[cfg(not(windows))]
fn detect_now() -> VoiceInputAvail {
    VoiceInputAvail {
        available: false,
        win10_legacy: false,
        online_speech_off: false,
    }
}

// ---------------------------------------------------------------------------
// Windows 实现
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn detect_now() -> VoiceInputAvail {
    let (os_gate, win10_legacy) = os_gate();
    let n_edition_ok = n_edition_ok();
    let online_speech_off = online_speech_on().map(|on| !on).unwrap_or(true);
    let avail = os_gate
        && component_anchor()
        && mic_allowed()
        && lang_supported_installed()
        && n_edition_ok
        && !elevated();
    VoiceInputAvail {
        available: avail,
        win10_legacy: avail && win10_legacy,
        online_speech_off: avail && online_speech_off,
    }
}

/// 版本门：HKLM CurrentVersion!CurrentBuildNumber。
/// Win11 ≥22000 → Voice Typing；Win10 16299–19045 → 旧听写；其余 → 无。
#[cfg(windows)]
fn os_gate() -> (bool, bool) {
    let Some(build) = reg_read_string(
        hklm(),
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .and_then(|s| s.trim().parse::<u32>().ok()) else {
        return (false, false);
    };
    if build >= 22_000 {
        (true, false)
    } else if (16_299..=19_045).contains(&build) {
        (true, true)
    } else {
        (false, false)
    }
}

/// 组件锚点：%WINDIR%\SystemApps\*\TextInputHost.exe（voice typing UI 宿主，
/// 通配覆盖新旧包布局）；兜底 ShellExperienceHost_*（Win10/Win11 旧布局）。
#[cfg(windows)]
fn component_anchor() -> bool {
    let Some(system_apps) = system_dir().map(|d| d.join("SystemApps")) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(&system_apps) else {
        return false;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("ShellExperienceHost_") {
            return true;
        }
        if e.path().join("TextInputHost.exe").is_file() {
            return true;
        }
    }
    false
}

/// 麦克风权限：ConsentStore\microphone!Value == "Allow"（机器级总开关）。
#[cfg(windows)]
fn mic_allowed() -> bool {
    reg_read_string(
        hkcu(),
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone",
        "Value",
    )
    .is_some_and(|v| v.trim().eq_ignore_ascii_case("Allow"))
}

/// 在线语音识别开关：OnlineSpeechPrivacy!HasAccepted == 1。新装机键缺失
/// = 默认关（26H2 实测）；关着时按 Win+H 系统自弹引导，属预期。
#[cfg(windows)]
fn online_speech_on() -> Option<bool> {
    reg_read_u32(
        hkcu(),
        r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy",
        "HasAccepted",
    )
    .map(|v| v == 1)
}

/// 语言支持：用户已装载语言（Control Panel\International\User Profile 子键
/// = BCP-47 tag）∩ 官方 46 语言（按主语言段比对）。识别全在云端，语音语言
/// 特征包非必需。枚举失败 → 不支持（fail-closed）。
#[cfg(windows)]
fn lang_supported_installed() -> bool {
    reg_enum_subkeys(hkcu(), r"Control Panel\International\User Profile")
        .map(|tags| tags.iter().any(|t| lang_supported(t)))
        .unwrap_or(false)
}

/// 官方 46 语言的主语言段（zh-CN/zh-TW/zh-HK 归并 zh；en/fr/pt/es 各变体
/// 归并主段）。仅本集内比对，与区域变体无关。
pub(crate) fn lang_supported(tag: &str) -> bool {
    const SUPPORTED: &[&str] = &[
        "bg", "zh", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "gu", "hi", "hu", "ga",
        "it", "ja", "ko", "lv", "lt", "mt", "mr", "nb", "pl", "pt", "ro", "ru", "sk", "sl", "es",
        "sv", "ta", "te", "th", "tr", "vi",
    ];
    let base = tag
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    SUPPORTED.contains(&base.as_str())
}

/// Win11 N 版：EditionID 含 N 且 Media Foundation 未装（System32\mfplat.dll
/// 缺失）→ Voice Typing 不工作（官方 Media Feature Pack 文档实锤）。非 N
/// 版恒 true；N 版已装 MFP 也 true。
#[cfg(windows)]
fn n_edition_ok() -> bool {
    let Some(edition) = reg_read_string(
        hklm(),
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "EditionID",
    ) else {
        return true; // 读不到不拦（非关键信号，别误伤）
    };
    if !edition.ends_with('N') {
        return true;
    }
    system_dir()
        .map(|d| d.join("mfplat.dll").is_file())
        .unwrap_or(true)
}

/// PF 提权运行 → UIPI 拦截注入，整链失效 → 判不可用（隐藏入口）。
#[cfg(windows)]
fn elevated() -> bool {
    // IsUserAnAdmin（Shell32）虽标注 deprecated 但语义精确且零依赖
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

#[cfg(windows)]
fn system_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .or_else(|| Some(std::path::PathBuf::from(r"C:\WINDOWS")))
}

// ---------------------------------------------------------------------------
// 注册表读取（RegGetValueW：REG_SZ / REG_DWORD）与子键枚举（RegEnumKeyExW）
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn hkcu() -> windows::Win32::System::Registry::HKEY {
    windows::Win32::System::Registry::HKEY_CURRENT_USER
}

#[cfg(windows)]
fn hklm() -> windows::Win32::System::Registry::HKEY {
    windows::Win32::System::Registry::HKEY_LOCAL_MACHINE
}

/// 读 REG_SZ（宽字符 UTF-16LE，RegGetValueW 可能不补 NUL，手工截断）。
#[cfg(windows)]
fn reg_read_string(
    hkey: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value: &str,
) -> Option<String> {
    use windows::Win32::System::Registry::{REG_VALUE_TYPE, RRF_RT_REG_SZ, RegGetValueW};

    let (subkey_w, value_w) = (to_wide(subkey), to_wide(value));
    let mut len: u32 = 512;
    // 轮转扩容直到缓冲装得下（RegGetValueW 返回 ERROR_MORE_DATA=234）
    for _ in 0..6 {
        let mut buf = vec![0u8; len as usize];
        let mut ty = REG_VALUE_TYPE(0);
        let err = unsafe {
            RegGetValueW(
                hkey,
                windows::core::PCWSTR(subkey_w.as_ptr()),
                windows::core::PCWSTR(value_w.as_ptr()),
                RRF_RT_REG_SZ,
                Some(std::ptr::addr_of_mut!(ty)),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        };
        if err.is_ok() {
            return Some(utf16_from_bytes(&buf[..len as usize]));
        }
        if err.0 != 234 {
            return None;
        }
        len *= 2;
    }
    None
}

/// 读 REG_DWORD。
#[cfg(windows)]
fn reg_read_u32(
    hkey: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value: &str,
) -> Option<u32> {
    use windows::Win32::System::Registry::{REG_VALUE_TYPE, RRF_RT_REG_DWORD, RegGetValueW};

    let (subkey_w, value_w) = (to_wide(subkey), to_wide(value));
    let mut out: u32 = 0;
    let mut len: u32 = 4;
    let mut ty = REG_VALUE_TYPE(0);
    let err = unsafe {
        RegGetValueW(
            hkey,
            windows::core::PCWSTR(subkey_w.as_ptr()),
            windows::core::PCWSTR(value_w.as_ptr()),
            RRF_RT_REG_DWORD,
            Some(std::ptr::addr_of_mut!(ty)),
            Some(std::ptr::addr_of_mut!(out).cast()),
            Some(&mut len),
        )
    };
    err.is_ok().then_some(out)
}

/// 枚举子键名（RegEnumKeyExW 逐个直到 ERROR_NO_MORE_ITEMS=259）。
#[cfg(windows)]
fn reg_enum_subkeys(
    hkey: windows::Win32::System::Registry::HKEY,
    subkey: &str,
) -> Option<Vec<String>> {
    use windows::Win32::System::Registry::{KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};

    let mut hsub = Default::default();
    let err = unsafe {
        RegOpenKeyExW(
            hkey,
            windows::core::PCWSTR(to_wide(subkey).as_ptr()),
            Some(0u32),
            KEY_READ,
            &mut hsub,
        )
    };
    if err.is_err() {
        return None;
    }
    let mut out = Vec::new();
    let mut name_buf = [0u16; 256];
    for ix in 0..512u32 {
        let mut name_len = 256u32;
        let err = unsafe {
            RegEnumKeyExW(
                hsub,
                ix,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        if err.0 == 259 {
            break;
        }
        if err.is_err() {
            continue;
        }
        out.push(String::from_utf16_lossy(&name_buf[..name_len as usize]));
    }
    unsafe {
        let _ = RegCloseKey(hsub);
    }
    Some(out)
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// RegGetValueW 的字节缓冲（UTF-16LE，可能带一个尾 NUL）转 String。
#[cfg(windows)]
fn utf16_from_bytes(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// SendInput：Win↓ H↓ H↑ Win↑（识别结果打进发键那一刻的前台焦点）
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn send_win_h_impl() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
        VK_LWIN,
    };
    const VK_H: u16 = 0x48;

    let ki = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: usize::default(),
            },
        },
    };
    let seq = [
        ki(VK_LWIN.0, false),
        ki(VK_H, false),
        ki(VK_H, true),
        ki(VK_LWIN.0, true),
    ];
    unsafe {
        SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
    }
}

// ---------------------------------------------------------------------------
// 纯逻辑测试（不碰注册表/文件系统）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::lang_supported;

    #[test]
    fn lang_tags() {
        for tag in [
            "zh-Hans-CN",
            "zh-CN",
            "zh-TW",
            "zh-HK",
            "en-US",
            "en-GB",
            "ja-JP",
            "fr-CA",
            "nb-NO",
            "pt-BR",
        ] {
            assert!(lang_supported(tag), "应支持: {tag}");
        }
        assert!(!lang_supported("yue-Hant-HK"), "粤语不在官方列表");
        assert!(!lang_supported("xx-YY"));
        assert!(!lang_supported("sw"));
    }

    /// 真实注册表链路端到端（FFI 管线通不通，读本机实值验证）
    #[cfg(windows)]
    #[test]
    fn real_registry_plumbing() {
        let build = super::reg_read_string(
            super::hklm(),
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuildNumber",
        );
        assert!(
            build
                .as_deref()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .is_some_and(|b| b >= 10_000),
            "build 读取异常: {build:?}"
        );
        let langs =
            super::reg_enum_subkeys(super::hkcu(), r"Control Panel\International\User Profile");
        assert!(langs.is_some(), "用户语言列表枚举失败");
    }
}
