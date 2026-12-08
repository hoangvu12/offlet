use std::io;

use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const PROG_ID: &str = "Offlet.xlsx";
const EXTENSION: &str = ".xlsx";

pub fn register() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let exe = exe.display();
    let open = format!("\"{exe}\" \"%1\"");
    let classes = RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes")?.0;

    let (prog, _) = classes.create_subkey(PROG_ID)?;
    prog.set_value("", &"Excel workbook")?;
    prog.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{exe}\",0"))?;
    prog.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;

    classes.create_subkey(format!(r"{EXTENSION}\OpenWithProgids"))?.0.set_value(PROG_ID, &"")?;

    let (app, _) = classes.create_subkey(r"Applications\offlet.exe")?;
    app.set_value("FriendlyAppName", &"Offlet")?;
    app.create_subkey("SupportedTypes")?.0.set_value(EXTENSION, &"")?;
    app.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;
    Ok(())
}

pub fn unregister() -> io::Result<()> {
    let classes = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Classes", winreg::enums::KEY_ALL_ACCESS)?;
    let _ = classes.delete_subkey_all(PROG_ID);
    let _ = classes.delete_subkey_all(r"Applications\offlet.exe");
    if let Ok(progids) = classes.open_subkey_with_flags(format!(r"{EXTENSION}\OpenWithProgids"), winreg::enums::KEY_ALL_ACCESS) {
        let _ = progids.delete_value(PROG_ID);
    }
    Ok(())
}
