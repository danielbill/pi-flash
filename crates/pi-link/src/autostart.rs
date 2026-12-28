//! 开机自动启动（设置-其他「开机自动启动」）：HKCU
//! `Software\Microsoft\Windows\CurrentVersion\Run` 单值的开关层。
//!
//! 标准用户级自启（无需管理员）：值名固定 [`RUN_VALUE_NAME`]，数据 =
//! 引号包裹的当前 exe 全路径（写入时取 `std::env::current_exe()`）。
//! 生效语义 =「谁 on 谁注册」：设置页开开关、以及**每次启动 pref 为 on**
//! 时都写当前 exe（幂等，见 app `startup::boot`）——路径漂移/被同机另一
//! 实例误删都由下一次 on 实例启动自然覆盖。off = 删值（只在设置页关开关
//! 时发生，启动 off 不碰注册表），值不存在视为已是目标态。发版只出
//! Windows x64，非 Windows 恒 false。

/// Run 值名（注册表里唯一标识 PF 自启项）。
pub const RUN_VALUE_NAME: &str = "pi-flash";

/// HKCU Run 子键路径。
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// ERROR_FILE_NOT_FOUND 的 HRESULT（0x8007_0002，FACILITY_WIN32=7）：
/// remove_value 对不存在值的报错码，视为已处于目标态。
const HRESULT_FILE_NOT_FOUND: i32 = -2147024894;

/// 注册表数据串：引号包裹 exe 全路径（含空格路径也安全）。
pub fn run_command(exe: &std::path::Path) -> String {
    format!("\"{}\"", exe.display())
}

/// 开关开机自启。on = 写 Run 值（exe = 当前进程）；off = 删 Run 值。
/// 返回注册表操作是否成功——失败时调用方不应落盘 pref（UI 态保持真实）。
#[cfg(windows)]
pub fn set_enabled(on: bool) -> bool {
    use windows_registry::CURRENT_USER;

    // create：Run 键理论上恒存在，但保险起见允许创建。
    let Ok(key) = CURRENT_USER.create(RUN_KEY) else {
        #[cfg(debug_assertions)]
        eprintln!("[autostart] open Run 键失败");
        return false;
    };
    if on {
        let Some(exe) = std::env::current_exe().ok().filter(|p| p.is_file()) else {
            #[cfg(debug_assertions)]
            eprintln!("[autostart] current_exe 不可用");
            return false;
        };
        key.set_string(RUN_VALUE_NAME, run_command(&exe)).is_ok()
    } else {
        match key.remove_value(RUN_VALUE_NAME) {
            Ok(()) => true,
            // 值不存在 = 已是目标态（HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)）。
            Err(e) if e.code().0 == HRESULT_FILE_NOT_FOUND => true,
            Err(_) => false,
        }
    }
}

/// 非 Windows：暂不实现（恒 false，开关不落盘）。
#[cfg(not(windows))]
pub fn set_enabled(_on: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_quotes_path() {
        let p = std::path::Path::new(r"D:\softwares\node\pi-flash.exe");
        assert_eq!(run_command(p), r#""D:\softwares\node\pi-flash.exe""#);
        let sp = std::path::Path::new(r"C:\My Apps\pi flash.exe");
        assert_eq!(run_command(sp), r#""C:\My Apps\pi flash.exe""#);
    }
}
