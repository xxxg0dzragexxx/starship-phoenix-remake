// SPDX-License-Identifier: GPL-3.0-or-later
//! Test the exact desktop shortcut writer in an isolated working directory.
#[allow(dead_code)]
#[path="../src/bin/setup/host.rs"] mod host;
use std::path::PathBuf;
use windows::{core::{Interface,PCWSTR},Win32::{System::Com::*,UI::Shell::*}};
fn main(){
    let root=std::env::current_dir().unwrap();
    let target=root.join("Test copy [03] & Étoile");
    let path=root.join("Test shortcut.lnk");
    assert!(!path.exists()&&!target.exists());
    host::shortcut(&path,&target).unwrap();
    assert!(path.is_file());
    unsafe{
        CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().unwrap();
        {
            let link:IShellLinkW=CoCreateInstance(&ShellLink,None,CLSCTX_INPROC_SERVER).unwrap();
            let file:IPersistFile=link.cast().unwrap();
            file.Load(PCWSTR(host::wide(&path).as_ptr()),STGM_READ).unwrap();
            let mut exe=vec![0;32768];let mut wd=vec![0;32768];
            link.GetPath(&mut exe,std::ptr::null_mut(),SLGP_RAWPATH.0 as u32).unwrap();
            link.GetWorkingDirectory(&mut wd).unwrap();
            let value=|v:&[u16]|PathBuf::from(String::from_utf16_lossy(&v[..v.iter().position(|&b|b==0).unwrap()]));
            assert_eq!(value(&exe),target.join("rac3-play.exe"));
            assert_eq!(value(&wd),target);
        }
        CoUninitialize();
    }
    std::fs::remove_file(path).unwrap();
    println!("Verified shell link target and working directory.");
}
