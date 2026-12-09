use std::io;

use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::format::Format;

fn prog_id(format: Format) -> String {
    format!("Offlet.{}", format.extension())
}

pub fn register() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let exe = exe.display();
    let open = format!("\"{exe}\" \"%1\"");
    let classes = RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes")?.0;

    let (app, _) = classes.create_subkey(r"Applications\offlet.exe")?;
    app.set_value("FriendlyAppName", &"Offlet")?;
    app.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;
    let (supported, _) = app.create_subkey("SupportedTypes")?;

    for format in Format::ALL {
        let prog_id = prog_id(format);
        let (prog, _) = classes.create_subkey(&prog_id)?;
        prog.set_value("", &format.kind())?;
        prog.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{exe}\",0"))?;
        prog.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;
        for extension in format.extensions() {
            classes.create_subkey(format!(r".{extension}\OpenWithProgids"))?.0.set_value(&prog_id, &"")?;
            supported.set_value(format!(".{extension}"), &"")?;
        }
    }
    tell_shell();
    Ok(())
}

fn tell_shell() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}

pub fn unregister() -> io::Result<()> {
    let classes = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Classes", winreg::enums::KEY_ALL_ACCESS)?;
    let _ = classes.delete_subkey_all(r"Applications\offlet.exe");
    for format in Format::ALL {
        let prog_id = prog_id(format);
        let _ = classes.delete_subkey_all(&prog_id);
        for extension in format.extensions() {
            if let Ok(progids) = classes.open_subkey_with_flags(format!(r".{extension}\OpenWithProgids"), winreg::enums::KEY_ALL_ACCESS) {
                let _ = progids.delete_value(&prog_id);
            }
        }
    }
    tell_shell();
    Ok(())
}
