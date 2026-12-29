// SPDX-License-Identifier: GPL-3.0-or-later
use phoenix::{R,key,reparse,safe_part};
use std::{ffi::OsStr,fs::{self,File,OpenOptions},io,path::{Path,PathBuf},os::windows::{ffi::OsStrExt,fs::OpenOptionsExt,io::AsRawHandle},ptr::{null,null_mut},time::{Instant,Duration}};
use windows_sys::Win32::{Foundation::*,Storage::FileSystem::*,System::{Diagnostics::ToolHelp::*,Threading::*}};
use windows::{core::{Interface,PCWSTR},Win32::{System::Com::*,UI::Shell::{IShellLinkW,ShellLink}}};

pub fn wide(s:impl AsRef<OsStr>)->Vec<u16>{s.as_ref().encode_wide().chain([0]).collect()}
pub fn clean(p:&Path)->PathBuf {
    let s=p.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}
pub fn display(p:&Path)->String {clean(p).to_string_lossy().replace('/',"\\")}
pub fn lower(p:&Path)->PathBuf {PathBuf::from(key(&display(p)))}
pub fn inside(a:&Path,b:&Path)->bool {lower(a).starts_with(lower(b))}
pub fn overlaps(a:&Path,b:&Path)->bool {inside(a,b)||inside(b,a)}
pub fn present(p:&Path)->bool {fs::symlink_metadata(p).map_or_else(|e|e.kind()!=io::ErrorKind::NotFound,|_|true)}
pub fn redirect(p:&Path)->bool {fs::symlink_metadata(p).is_ok_and(|m|reparse(&m))}
pub fn dir(p:&Path)->R<PathBuf>{
    let fail=||format!("Choose a readable folder on a local drive instead of {}.",display(p));
    let a=std::path::absolute(p).map_err(|_|fail())?;
    let ok=|path:&Path| {
        let s=display(path);
        if s.as_bytes().get(1)!=Some(&b':') || !s.as_bytes()[0].is_ascii_alphabetic(){return false}
        let root=wide(format!("{}:\\",&s[..1]));
        matches!(unsafe{GetDriveTypeW(root.as_ptr())},2|3|6)
    };
    if !ok(&a){return Err(fail())}
    let a=clean(&fs::canonicalize(&a).map_err(|_|fail())?);
    if !ok(&a)||!a.is_dir(){return Err(fail())}
    Ok(a)
}
// Canonicalize existing parents before testing containment. Do not resolve a
// junction masquerading as a target, even if it leads to a valid installation.
pub fn target(p:&Path)->R<PathBuf>{
    let msg="Choose a new folder or an empty folder on the game data drive.";
    let a=std::path::absolute(p).map_err(|_|msg)?;
    let leaf=a.file_name().and_then(OsStr::to_str).filter(|n|safe_part(n)).ok_or(msg)?;
    let d=dir(a.parent().ok_or(msg)?)?.join(leaf);
    if redirect(&d){return Err("Choose a regular folder instead of a shortcut or junction.".into())}
    if present(&d){dir(&d)}else{Ok(d)}
}
pub fn access(p:&Path,rights:u32)->io::Result<File>{
    OpenOptions::new().access_mode(rights).share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT).open(p)
}
/// The all-ones access FILETIME is a per-open suppression flag. It does
/// not set a timestamp on disk. Windows requires the attribute right to
/// set that flag. Never request write-data, append-data or truncate rights.
/// Drop even the attribute right before handing the stream to a reader.
pub fn preserved(p:&Path)->io::Result<File>{
    use std::os::windows::io::FromRawHandle;
    let open=|rights|{
        let f=OpenOptions::new().access_mode(rights).share_mode(7).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p)?;
        if reparse(&f.metadata()?){return Err(io::Error::other("Linked file."))}
        Ok(f)
    };
    let initial=match open(FILE_GENERIC_READ|FILE_WRITE_ATTRIBUTES){
        // A folder without that right. Windows may note the time of reading there, nothing else changes.
        Err(e) if e.raw_os_error()==Some(5)=>return open(FILE_GENERIC_READ),
        f=>f?,
    };
    let keep=FILETIME{dwLowDateTime:u32::MAX,dwHighDateTime:u32::MAX};
    unsafe{
        if SetFileTime(initial.as_raw_handle(),null(),&keep,null())==0{return Err(io::Error::last_os_error())}
        let process=GetCurrentProcess();
        let mut reader=null_mut();
        if DuplicateHandle(process,initial.as_raw_handle(),process,&mut reader,FILE_GENERIC_READ,0,0)==0{
            return Err(io::Error::last_os_error())
        }
        drop(initial);
        Ok(File::from_raw_handle(reader))
    }
}
pub fn unchanged(p:&Path)->io::Result<Vec<u8>>{
    use std::io::Read;
    let mut f=preserved(p)?;
    let mut bytes=Vec::with_capacity(f.metadata()?.len().min(768<<20) as usize);
    f.read_to_end(&mut bytes)?;
    Ok(bytes)
}
pub fn unchanged_text(p:impl AsRef<Path>)->io::Result<String>{
    String::from_utf8(unchanged(p.as_ref())?).map_err(|_|io::Error::other("Invalid text."))
}
pub fn volume(dir:&Path)->R<(u32,bool,u64)>{
    let msg="Choose a writable folder on the game data drive.";
    let h=access(dir,FILE_READ_ATTRIBUTES).map_err(|_|msg)?;
    let (mut id,mut flags,mut free)=(0,0,0);
    unsafe {
        if GetVolumeInformationByHandleW(h.as_raw_handle(),null_mut(),0,&mut id,null_mut(),&mut flags,null_mut(),0)==0 ||
           GetDiskFreeSpaceExW(wide(dir).as_ptr(),&mut free,null_mut(),null_mut())==0 {return Err(msg.into())}
    }
    Ok((id,flags&0x00400000!=0,free))
}
pub fn identity(f:&File)->io::Result<(u32,u32,u32)>{
    let mut i=BY_HANDLE_FILE_INFORMATION::default();
    if unsafe{GetFileInformationByHandle(f.as_raw_handle(),&mut i)}==0{return Err(io::Error::last_os_error())}
    Ok((i.dwVolumeSerialNumber,i.nFileIndexHigh,i.nFileIndexLow))
}
pub fn running(pid:u32)->bool{unsafe{
    let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
    if h.is_null(){return GetLastError()==ERROR_ACCESS_DENIED}
    let _guard=Instance(h);
    let mut code=0;
    GetExitCodeProcess(h,&mut code)!=0&&code==259
}}
pub struct Instance(HANDLE);
impl Drop for Instance {fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
pub fn unique()->R<Instance>{unsafe{
    let name=wide(r"Local\Lightbox.Phoenix.Setup.1");
    let m=CreateMutexW(null(),0,name.as_ptr());
    if m.is_null()||GetLastError()==ERROR_ALREADY_EXISTS {
        if !m.is_null(){CloseHandle(m);}
        Err("Close the other Setup window before starting another copy.".into())
    }else{Ok(Instance(m))}
}}
// Processes owned by another user may deny QueryFullProcessImageName.
// Ask the filesystem whether this PID actually maps either selected image.
// On filesystems without that query, keep the conservative refusal.
fn maps_image(root:&Path,pid:u32)->bool{
    use windows_sys::Wdk::Storage::FileSystem::{NtQueryInformationFile,FileProcessIdsUsingFileInformation};
    let path=root.join("rac3-play.exe");
    if !present(&path){return false}
    let Ok(f)=File::open(path) else{return true};
    let mut status=windows_sys::Win32::System::IO::IO_STATUS_BLOCK::default();
    // ULONG count, alignment padding, then ULONG_PTR ProcessIdList[] on x64.
    let mut entries=[0usize;2048];
    let code=unsafe{NtQueryInformationFile(f.as_raw_handle(),&mut status,entries.as_mut_ptr().cast(),
        std::mem::size_of_val(&entries) as u32,FileProcessIdsUsingFileInformation)};
    let n=entries[0] as u32 as usize;
    code<0 || n>=entries.len() || entries[1..1+n].contains(&(pid as usize))
}
pub fn stopped(game:&Path,to:&Path)->R<()>{unsafe{
    let snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
    if snapshot==INVALID_HANDLE_VALUE{return Err("Close the game and start Setup again.".into())}
    let _guard=Instance(snapshot);
    let mut p=PROCESSENTRY32W::default();p.dwSize=std::mem::size_of_val(&p) as u32;
    let mut ok=Process32FirstW(snapshot,&mut p);
    if ok==0{return Err("Close the game and start Setup again.".into())}
    while ok!=0{
        let n=p.szExeFile.iter().position(|&v|v==0).unwrap_or(p.szExeFile.len());
        if String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case("rac3-play.exe"){
            let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,p.th32ProcessID);
            let mut buf=vec![0;32768];let mut len=buf.len() as u32;
            let known=!h.is_null() && QueryFullProcessImageNameW(h,0,buf.as_mut_ptr(),&mut len)!=0;
            if !h.is_null(){CloseHandle(h);}
            let exe=PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
            let exe=fs::canonicalize(&exe).unwrap_or(exe);
            if (known&&(inside(&exe,game)||inside(&exe,to))) ||
               (!known&&(maps_image(game,p.th32ProcessID)||maps_image(to,p.th32ProcessID))){return Err("Close RAC-RS 3 and try again.".into())}
        }
        ok=Process32NextW(snapshot,&mut p);
    }
    Ok(())
}}
pub fn retry<T>(mut f:impl FnMut()->io::Result<T>)->io::Result<T>{
    let t=Instant::now();
    loop {match f(){
        Err(e) if matches!(e.raw_os_error(),Some(5|32|33|145|303)) && t.elapsed().as_secs()<4 =>
            std::thread::sleep(Duration::from_millis(90)),
        res=>return res,
    }}
}
// Unlike std::fs::rename on Windows this never overwrites a racing destination.
pub fn rename(a:&Path,b:&Path)->R<()>{
    let long=|p:&Path|wide(format!(r"\\?\{}",display(p).replace('/',"\\")));
    let (from,to)=(long(a),long(b));
    retry(|| if unsafe{MoveFileExW(from.as_ptr(),to.as_ptr(),0)}==0 {Err(io::Error::last_os_error())}else{Ok(())})
        .map_err(|_|format!("Close any programs using {} and try again.",display(a)))
}
fn unlink(p:&Path,is_dir:bool)->io::Result<()>{
    if is_dir {return fs::remove_dir(p)}
    match fs::remove_file(p) {
        Err(e) if e.kind()==io::ErrorKind::PermissionDenied=>{
            // Never clear the read-only attribute on a shared file.
            let h=access(p,DELETE)?;
            let d=FILE_DISPOSITION_INFO_EX {Flags:FILE_DISPOSITION_FLAG_DELETE|FILE_DISPOSITION_FLAG_POSIX_SEMANTICS|FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE};
            if unsafe{SetFileInformationByHandle(h.as_raw_handle(),FileDispositionInfoEx,(&d as *const FILE_DISPOSITION_INFO_EX).cast(),std::mem::size_of_val(&d) as u32)}==0 {return Err(e)}
            Ok(())
        }
        result=>result
    }
}
fn pinned(p:&Path)->io::Result<File>{
    OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(FILE_SHARE_READ|FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT).open(p)
}
pub fn purge(p:&Path)->io::Result<()>{
    // Pin each directory against a rename while enumerating its children.
    let md=fs::symlink_metadata(p)?;
    if md.is_dir()&&!reparse(&md) {
        let h=retry(||pinned(p))?;
        if reparse(&h.metadata()?){return Err(io::Error::other("Folder changed during removal."))}
        // The proof of who made the folder goes last. Until then a later run can finish the work.
        let mut last=None;
        for entry in fs::read_dir(p)? {
            let q=entry?.path();
            if q.file_name().is_some_and(|n|n=="phoenix-remake"){last=Some(q);continue}
            purge(&q)?
        }
        if let Some(q)=last{purge(&q)?}
    }
    use std::os::windows::fs::MetadataExt;
    retry(||unlink(p,md.file_attributes()&FILE_ATTRIBUTE_DIRECTORY!=0))
}
pub fn check_delete(p:&Path)->R<()>{
    fn visit(p:&Path)->io::Result<()>{
        let f=retry(||access(p,DELETE|FILE_READ_ATTRIBUTES))?;
        let md=f.metadata()?;
        if md.is_dir()&&!reparse(&md){
            for e in fs::read_dir(p)?{visit(&e?.path())?}
        }
        Ok(())
    }
    visit(p).map_err(|_|"Close any files open in the copy and try again.".into())
}
pub fn desktop()->R<PathBuf>{unsafe{
    use windows_sys::Win32::{System::Com::CoTaskMemFree,UI::Shell::{SHGetKnownFolderPath,FOLDERID_Desktop}};
    let mut s=null_mut();
    if SHGetKnownFolderPath(&FOLDERID_Desktop,0,null_mut(),&mut s)<0 {return Err("Turn off the desktop shortcut and try again.".into())}
    let mut n=0;while *s.add(n)!=0 {n+=1}
    let p=PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(s,n)));
    CoTaskMemFree(s.cast());dir(&p)
}}
pub fn shortcut(temp:&Path,to:&Path)->R<()>{
    let create=||->windows::core::Result<()> {unsafe{
        let link:IShellLinkW=CoCreateInstance(&ShellLink,None,CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(wide(to.join("rac3-play.exe")).as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(wide(to).as_ptr()))?;
        let file:IPersistFile=link.cast()?;
        file.Save(PCWSTR(wide(temp).as_ptr()),true)
    }};
    let msg="Turn off the desktop shortcut or choose a writable desktop.";
    unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|_|msg)?}
    let res=create();
    unsafe{CoUninitialize()}
    res.map_err(|_|msg.into())
}

