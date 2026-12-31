// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use host::*;
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,HashSet},io::Read,os::windows::fs::MetadataExt,sync::atomic::AtomicUsize};
use windows_sys::Win32::Storage::FileSystem::{DELETE,FILE_ADD_FILE,FILE_ADD_SUBDIRECTORY,FILE_READ_ATTRIBUTES};

const MARK:&str="phoenix-remake/installed.json";
const LOG:&str="phoenix-remake/install.log";
const LIST:usize=64<<20;
const OWNER:&str="Lightbox.Phoenix.1";
const WRONG:&str="Choose the copy made by this Setup.";
const SPACE:&str="Free more space on the game data drive and try again.";
const PERM:&str="Choose a folder where you can create and remove files.";
const FINISH:&str="Finish the game installation or update in the RAC-RS Launcher.";
const OWN:&str="Looking for your own files";
const TORN:&str="The list of files in this copy is damaged. Keep this folder. Install into a new one and take your saves (folder player) and your own files over.";
const KEPT:&str=r"Starship Phoenix\Changed files before the update";
/// The first file in every folder that Setup makes: who made it, and for which copy. Without it nothing is cleared away.
const PROOF:&str="phoenix-remake/setup.txt";
const ROOTS:[&str;9]=["generated","galaxy","levelup","omni","licenses","mods","player","tools","profiles"];

#[derive(Serialize,Deserialize)]
/// `time` is the write time of the file in the copy. A link has no sum: it is the file of the original game.
/// The kind "own" marks what the player had added or changed in the mods of the previous copy.
struct Record{path:String,kind:String,size:u64,time:u64,sha256:String}
#[derive(Serialize,Deserialize,Clone)]
struct Shortcut{name:String,sha256:String}
#[derive(Serialize,Deserialize)]
struct Installed{
    #[serde(default)] rooms:Rooms, // preceding kits always installed the bay
    format:String,version:String,source:PathBuf,data:PathBuf,folder:PathBuf,
    icon:Option<Shortcut>,files:Vec<Record>,
}
fn receipt(root:&Path)->R<Installed>{
    let p=root.join(MARK);
    if redirect(root)||redirect(&root.join("phoenix-remake"))||redirect(&p)
        ||!p.metadata().is_ok_and(|m|m.is_file()&&m.len()<=LIST as u64){return Err(WRONG.into())}
    let m:Installed=serde_json::from_slice(&unchanged(&p).map_err(|_|WRONG)?).map_err(|_|WRONG)?;
    if m.format!=OWNER || m.version.is_empty() || !m.folder.is_absolute() || !m.source.is_absolute()
        || !m.data.is_absolute() || overlaps(root,&m.source)||overlaps(root,&m.data)
        || !m.files.iter().any(|r|key(&r.path)=="rac3-play.exe")
        || !m.files.iter().all(|r|safe_path(&r.path)&&(matches!(r.kind.as_str(),"link"|"own")||valid_hash(&r.sha256)))
        || m.icon.as_ref().is_some_and(|s|!safe_part(&s.name)||!valid_hash(&s.sha256)){
        return Err(WRONG.into())
    }
    Ok(m)
}
fn proof(to:&Path)->String{format!("{OWNER}\r\n{}\r\n",display(to))}
fn signed(root:&Path,to:&Path)->bool{
    let p=root.join(PROOF);
    !redirect(root)&&!redirect(&root.join("phoenix-remake"))&&!redirect(&p)&&p.metadata().is_ok_and(|m|m.is_file()&&m.len()<=1<<20)
        &&unchanged_text(&p).is_ok_and(|s|key(&s)==key(&proof(to)))
}
/// Before a folder of ours is moved out of the way. It may be a copy that the player had renamed. The proof is always
/// a new file: nothing is written into the one that lies there, and one that is not ours stops the run.
fn sign(root:&Path,to:&Path)->R<()>{
    if signed(root,to){return Ok(())}
    let dir=root.join("phoenix-remake");
    let p=root.join(PROOF);
    if redirect(root)||redirect(&dir)||redirect(&p)||present(&p)&&!unchanged_text(&p).is_ok_and(|s|s.starts_with(OWNER)){
        return Err(format!("Move {} to another folder and try again.",display(&p)))
    }
    fs::create_dir_all(&dir).map_err(|_|PERM)?;
    let new=sibling(&dir,"proof");
    if fs::write(&new,proof(to)).and_then(|_|fs::rename(&new,&p)).is_err()||!signed(root,to){
        let _=fs::remove_file(&new);
        return Err(PERM.into())
    }
    Ok(())
}
// A copy may have been moved or renamed. A second copy beside the recorded one is not ours, unless its proof names it.
fn marker(root:&Path)->R<Installed>{
    let m=receipt(root).map_err(|e|if signed(root,root){TORN.into()}else{e})?;
    if lower(&m.folder)!=lower(root)&&present(&m.folder)&&!signed(root,root){return Err(WRONG.into())}
    Ok(m)
}
pub fn existing(root:&Path)->bool {root.join(MARK).is_file()&&!redirect(root)&&!redirect(&root.join("phoenix-remake"))}
pub fn remembered(root:&Path)->Rooms {
    if existing(root){marker(root).map(|m|m.rooms).unwrap_or_default()}else{Rooms::All}
}
fn choose(requested:Option<Rooms>,previous:Option<&Installed>)->Rooms {
    requested.or_else(||previous.map(|m|m.rooms)).unwrap_or_default()
}
fn read_cfg(game:&Path)->R<String>{
    let p=game.join("generated/play.cfg");
    if redirect(&game.join("generated"))||redirect(&p){return Err(FINISH.into())}
    unchanged_text(&p).map_err(|e|blocked(&p,&e).unwrap_or_else(||"Repair generated/play.cfg in the RAC-RS Launcher.".into()))
}
fn blocked(p:&Path,e:&std::io::Error)->Option<String>{
    match e.raw_os_error(){
        Some(5)=>Some(format!("Windows does not let Setup read {}. Check the permissions of that folder.",display(p))),
        Some(32|33)=>Some(format!("Close the launcher or the program that uses {} and try again.",display(p))),
        _=>None,
    }
}
fn field<'a>(cfg:&'a str,k:&str)->Option<&'a str>{
    cfg.trim_start_matches('\u{feff}').lines().filter_map(|l|l.split_once('='))
        .filter(|(n,v)|n.trim()==k&&!v.trim().is_empty()).map(|(_,v)|v.trim()).last()
}
pub fn data_dir(game:&Path)->R<PathBuf>{
    let cfg=read_cfg(game)?;
    dir(&game.join(field(&cfg,"data").unwrap_or("data")))
}
// A copy uses its own folders. A redirection of the original would send its saves or mods elsewhere.
fn redirection(name:&str)->bool{
    let n=name.trim().to_ascii_uppercase();
    n.ends_with("DIR")||n.ends_with("ROOT")||matches!(n.as_str(),"RAC_REMAKE"|"RAC_OMNI")
}
fn config(root:&Path,game:&Path,settings:&Settings)->R<Vec<u8>>{
    let cfg=read_cfg(root)?;
    let msg="Select the original disc image in the RAC-RS Launcher and try again.";
    let find=|dir:&Path,cfg:&str|{
        let iso=std::path::absolute(dir.join(field(cfg,"iso")?)).ok()?;
        (!display(&iso).starts_with(r"\\")&&iso.is_file()).then_some(iso)
    };
    // The disc image may have moved since. Then the original game knows the new place.
    let iso=find(root,&cfg).or_else(||find(game,&read_cfg(game).ok()?)).ok_or(msg)?;
    let mut lines=vec![format!("iso={}",display(&iso))];
    for l in cfg.trim_start_matches('\u{feff}').lines(){
        let k=l.split_once('=').map(|(n,_)|n.trim()).unwrap_or("");
        if !matches!(k,"data"|"iso")&&!k.strip_prefix("set.").is_some_and(|s|settings.set.contains_key(s)||redirection(s)){
            lines.push(l.to_owned())
        }
    }
    for (k,v) in &settings.set{lines.push(format!("set.{k}={v}"))}
    Ok((lines.join("\r\n")+"\r\n").into_bytes())
}
/// The saves of the original, also when its settings keep them in another folder.
fn saves(game:&Path)->PathBuf{
    let other=read_cfg(game).ok().and_then(|c|field(&c,"set.RAC_PLAYER_DIR").map(|p|game.join(p)));
    other.filter(|p|p.is_dir()&&!redirect(p)).unwrap_or_else(||game.join("player"))
}
// The new parts are two mods, so the list has to be switched on. A list that is switched off as a whole
// holds its mods back as comments. Those stay comments. Ours go first, unless the player moved them.
fn active(root:&Path,s:&Settings)->R<Vec<u8>>{
    let p=root.join("mods/active.txt");
    if redirect(&root.join("mods"))||redirect(&p){return Err("Choose a regular mods folder.".into())}
    let text=if present(&p){unchanged_text(p).map_err(|_|"Close mods/active.txt and try again.")?}else{String::new()};
    let text=text.trim_start_matches('\u{feff}');
    let note=|l:&str|l.trim().strip_prefix('#').map(|n|n.trim().to_ascii_lowercase());
    let ours=|id:&str|s.mods.iter().any(|m|m.eq_ignore_ascii_case(id.trim()));
    let switch=|l:&str|note(l).and_then(|n|n.split_once(':').filter(|(_,v)|v.trim()=="off").map(|(k,_)|k.trim().to_owned()))
        .filter(|k|matches!(k.as_str(),"load mods"|"load texture packs"));
    let off:Vec<String>=text.lines().filter_map(switch).collect();
    let with_bay=ours("phoenix-room");
    let mut lines:Vec<String>=text.lines()
        .filter(|l|with_bay || !l.trim().eq_ignore_ascii_case("phoenix-room") && note(l).as_deref()!=Some("phoenix-room"))
        .filter(|l|switch(l).is_none()&&!note(l).is_some_and(|n|ours(&n))).map(|l|{
        // What the switch had kept off stays off, also when it was not marked in the list.
        let script=root.join("mods").join(l.trim()).join("omni-mod.json").is_file();
        let held=off.iter().any(|k|(k=="load mods")==script);
        if held&&note(l).is_none()&&!l.trim().is_empty()&&!ours(l){format!("# {}",l.trim())}else{l.to_owned()}
    }).collect();
    for id in s.mods.iter().rev(){
        let mut seen=false;
        lines.retain_mut(|l|{
            if !l.trim().eq_ignore_ascii_case(id){return true}
            if seen{return false}
            seen=true;
            if l.trim()!=id{*l=id.clone()}
            true
        });
        if !seen{
            let at=lines.iter().position(|l|!l.trim().is_empty()&&!l.trim().starts_with('#')).unwrap_or(lines.len());
            lines.insert(at,id.clone());
        }
    }
    Ok((lines.join("\r\n")+"\r\n").into_bytes())
}
pub fn default_to(game:&Path,s:&Settings)->PathBuf{
    let g=dir(game).unwrap_or_else(|_|game.to_owned());
    let data=data_dir(&g).unwrap_or_else(|_|g.join("data"));
    let same_volume=volume(&g).ok().zip(volume(&data).ok()).is_some_and(|(a,b)|a.0==b.0);
    let peer=if inside(&data,&g)||same_volume{&g}else{&data};
    peer.with_file_name(&s.folder)
}
fn check_game(g:&Path,data:&Path,s:&Settings)->R<()>{
    if !g.join("rac3-play.exe").is_file(){return Err("Choose the folder that holds rac3-play.exe.".into())}
    let p=g.join("VERSION");
    let version=unchanged_text(&p).map_err(|e|blocked(&p,&e).unwrap_or_else(||FINISH.into()))?;
    let version=version.trim_start_matches('\u{feff}').trim();
    if !s.game_versions.iter().any(|v|v==version){
        let number=|v:&str|v.split('.').map(|n|n.trim().parse().unwrap_or(0)).collect::<Vec<u32>>();
        let newer=s.game_versions.iter().all(|v|number(v)<number(version));
        return Err(format!("This version of the remake is made for RAC-RS 3 {}. Your game is {version}. {}",s.game_versions.join(" or "),
            if newer{"Look for a newer version of the remake."}else{"Update the game in the RAC-RS Launcher first."}))
    }
    if !g.join("generated/packs_done.txt").is_file() || present(&g.join("generated/u/swap.txt")) ||
        present(&data.join("ready")) || redirect(&data.join(".packs")) {
        return Err(FINISH.into())
    }
    #[derive(Deserialize)] struct Flag{complete:bool,off:bool}
    for name in ["characters","levelart","models","textures"]{
        let p=data.join(".packs").join(format!("{name}.json"));
        let ask=||format!("Turn on the {name} pack and finish downloading it in the RAC-RS Launcher.");
        if redirect(&p){return Err(ask())}
        let flag=unchanged(&p).map_err(|e|blocked(&p,&e).unwrap_or_else(ask))?;
        if !serde_json::from_slice::<Flag>(&flag).is_ok_and(|x|x.complete&&!x.off){return Err(ask())}
    }
    Ok(())
}
// The big game files are shared with the original. Everything small, and everything that the game, its mods,
// the launcher or a player may write, belongs to the copy alone.
fn writable(s:&str,len:u64)->bool {
    !s.contains('/')||s.starts_with("player/")||s.starts_with("data/.packs/")||
    (s.starts_with("generated/")&&!s.ends_with(".dll"))||(s.starts_with("mods/")&&len<=4<<20)
}
// The two settings files are written anew. The other names are the launcher's own state,
// and a list of another mod manager that would replace mods/active.txt.
fn left_out(k:&str)->bool{
    matches!(k,"generated/play.cfg"|"generated/setup.lock"|"generated/prepare.stop"|"mods/active.txt"|"mods/plugins.json")
        ||k.starts_with("generated/u/")||k.starts_with("generated/work/")
}
fn folder_of_mod(k:&str)->Option<&str>{k.strip_prefix("mods/")?.split_once('/').map(|(f,_)|f)}
/// `own`: it comes from the player's previous copy and not from the original.
struct Item {name:String,src:PathBuf,len:u64,copy:bool,own:bool}
struct Plan {
    rooms:Rooms,
    game:PathBuf,data:PathBuf,to:PathBuf,previous:Option<Installed>,links:Vec<Item>,copies:Vec<Item>,
    cfg:Vec<u8>,mods:Vec<u8>,icon:Option<PathBuf>,need:u64,free:u64,
}
fn enumerate(dir:&Path,rel:&str,map:&mut BTreeMap<String,Item>,force:bool,skip:&HashSet<String>,w:&Work)->R<()>{
    w.alive()?;
    let msg=||format!("Allow Setup to read {} and try again.",display(dir));
    if redirect(dir){return Err(format!("Choose a game without a linked folder at {rel}."))}
    for d in fs::read_dir(dir).map_err(|_|msg())?{
        let e=d.map_err(|_|msg())?;
        let m=e.metadata().map_err(|_|msg())?;
        let leaf=e.file_name().into_string().map_err(|_|msg())?;
        if !safe_part(&leaf){return Err(msg())}
        let name=format!("{rel}/{leaf}");
        if !safe_path(&name){return Err(format!("Shorten the very long folder names below {rel} in the game."))}
        let k=key(&name);
        if left_out(&k)||left_out(&format!("{k}/")){continue}
        if reparse(&m){return Err(format!("Move the shortcut or junction at {name} out of the game."))}
        if m.is_dir(){enumerate(&e.path(),&name,map,force,skip,w)?;continue}
        let id=if k.starts_with("player/"){k.clone()}else{logical(&k)};
        if skip.contains(&id){continue}
        // Both would get the same place in the list, and one save would be lost.
        if k.starts_with("player/")&&map.contains_key(&id){return Err(format!("Rename {name} in your saves. Its name is too close to another one."))}
        if k.ends_with(".rz") && map.get(&id).is_some_and(|v|!key(&v.name).ends_with(".rz")){continue}
        map.insert(id,Item{name,src:e.path(),len:m.len(),copy:force||writable(&k,m.len()),own:false});
    }
    Ok(())
}
fn inventory(game:&Path,data:&Path,to:&Path,old:Option<&Installed>,manifest:&Manifest,cross:bool,w:&Work)->R<(Vec<Item>,Vec<Item>)>{
    // Reserve unselected names too, including .rz aliases, when importing game data and old mods.
    let skip:HashSet<_>=manifest.entries.iter().map(|e|logical(&e.path))
        .chain(ROOM_FILES.into_iter().map(String::from)).collect();
    let mut map=BTreeMap::new();
    let mut names:HashSet<_>=["omniloader.dll","version","rac3-play.exe","files.txt","release_files.txt","play.cmd","setup.cmd"].into_iter().map(String::from).collect();
    for file in ["files.txt","release_files.txt"] {
        if let Ok(list)=unchanged_text(game.join(file)){
            for l in list.trim_start_matches('\u{feff}').lines(){
                let s=if file=="files.txt"{l.splitn(3,' ').nth(2).unwrap_or("")}else{l}.trim();
                if safe_part(s){names.insert(key(s));}
            }
        }
    }
    let msg="Allow Setup to read the game folder.";
    for d in fs::read_dir(game).map_err(|_|msg)? {
        let e=d.map_err(|_|msg)?;
        let name=e.file_name().to_string_lossy().into_owned();
        let id=logical(&name);
        if !names.contains(&id)||skip.contains(&id){continue}
        let m=e.metadata().map_err(|_|msg)?;
        if m.is_file()&&!reparse(&m){
            if key(&name).ends_with(".rz")&&map.contains_key(&id){continue}
            map.insert(id,Item{name,src:e.path(),len:m.len(),copy:true,own:false});
        }
    }
    enumerate(data,"data",&mut map,false,&skip,w)?;
    for d in ROOTS{
        let src=if d=="player"{saves(game)}else{game.join(d)};
        if d=="player"&&old.is_some(){continue}
        if present(&src){enumerate(&src,d,&mut map,cross||d=="player",&skip,w)?}
    }
    if let Some(old)=old{
        let player=to.join("player");
        if present(&player){enumerate(&player,"player",&mut map,true,&skip,w)?}
        // The copy has its own mods. What nobody touched there follows the original. What was
        // changed, added or deleted in the copy stays the way the player left it.
        let known:BTreeMap<_,_>=old.files.iter().map(|r|(key(&r.path),r)).collect();
        let had:HashSet<_>=known.keys().filter_map(|k|folder_of_mod(k)).collect();
        let dir=to.join("mods");
        map.retain(|k,_|folder_of_mod(k).is_none_or(|f|!had.contains(f)||present(&dir.join(f))));
        let mut mine=BTreeMap::new();
        if present(&dir){enumerate(&dir,"mods",&mut mine,false,&skip,w)?}
        for (k,v) in mine{
            if matches!(k.as_str(),"mods/settings.json"|"mods/active.txt.bak"){
                map.insert(k,Item{own:true,copy:true,..v});
                continue
            }
            if let Some(r)=known.get(&key(&v.name)){
                if r.kind=="remake"||r.kind!="own"&&map.contains_key(&k)&&v.src.symlink_metadata().is_ok_and(|m|untouched(&v.src,&m,r)){continue}
            }
            map.insert(k,Item{own:true,..v});
        }
        // Its shader cache has grown with the new parts.
        let made=|k:&str|k.starts_with("generated/shaders");
        if present(&to.join("generated/shaders")){
            map.retain(|k,_|!made(k));
            let mut mine=BTreeMap::new();
            enumerate(&to.join("generated"),"generated",&mut mine,false,&skip,w)?;
            map.extend(mine.into_iter().filter(|(k,_)|made(k)));
        }
    }
    let (links,mut copies):(Vec<_>,Vec<_>)=map.into_values().partition(|v|!v.copy);
    copies.sort_by_key(|v|std::cmp::Reverse(v.len));
    Ok((links,copies))
}
fn untouched(p:&Path,m:&fs::Metadata,r:&Record)->bool{
    !reparse(m)&&m.is_file()&&m.len()==r.size&&(m.last_write_time()==r.time||
        valid_hash(&r.sha256)&&preserved(p).ok().and_then(|f|total(f).ok()).is_some_and(|s|s==r.sha256))
}
fn total(mut f:File)->std::io::Result<String>{
    let mut sum=Sha256::new();
    let mut buf=vec![0;1<<20];
    loop{
        let n=f.read(&mut buf)?;
        if n==0{return Ok(format!("{:x}",sum.finalize()))}
        sum.update(&buf[..n]);
    }
}
/// All files of a copy that Setup did not put there, or that were changed since: pictures, presets, tools, mods.
/// A linked folder counts as one piece and is never entered. Left out is what the game, its mod menu and Setup
/// write for themselves, and the saves, which travel as a folder, unless they are asked for as well.
fn personal(w:&Work,root:&Path,files:&[Record],saves:bool)->R<Vec<PathBuf>>{
    let known:BTreeMap<_,_>=files.iter().map(|r|(key(&r.path),r)).collect();
    let mut found=vec![];
    let mut open=vec![PathBuf::new()];
    while let Some(at)=open.pop(){
        let dir=root.join(&at);
        let msg=||format!("Allow Setup to read {} and try again.",display(&dir));
        for e in fs::read_dir(&dir).map_err(|_|msg())?{
            w.alive()?;
            let e=e.map_err(|_|msg())?;
            let m=e.metadata().map_err(|_|msg())?;
            let name=at.join(e.file_name());
            let k=key(&name.to_string_lossy());
            if matches!(k.as_str(),MARK|LOG|PROOF|"generated/shaders"|"generated/u"|"generated/work"|"mods/active.txt"|"mods/active.txt.bak"|"mods/settings.json"|"mods/status.json")
                ||k=="player"&&!saves{continue}
            if m.is_dir()&&!reparse(&m){open.push(name);continue}
            // Among the files that the game makes, only a disc image or a picture can be the player's.
            let kind=k.rsplit_once('.').map_or("",|(_,e)|e);
            if k.starts_with("generated/")&&!matches!(kind,"iso"|"img"|"chd"|"cso"|"zso"|"mdf"|"nrg"|"gz"|"png"|"jpg"|"jpeg"|"bmp"|"mp4"|"mkv"){continue}
            if !known.get(&k).is_some_and(|r|r.kind!="own"&&untouched(&e.path(),&m,r)){found.push(name)}
        }
    }
    found.sort_unstable();
    Ok(found)
}
fn alike(a:&Path,b:&Path)->bool{
    let (Ok(x),Ok(y))=(fs::symlink_metadata(a),fs::symlink_metadata(b)) else{return false};
    x.is_file()&&y.is_file()&&!reparse(&x)&&!reparse(&y)&&x.len()==y.len()&&(number(a).is_some()&&number(a)==number(b)||
        preserved(a).and_then(total).ok().zip(preserved(b).and_then(total).ok()).is_some_and(|(a,b)|a==b))
}
/// Brings the player's own files from the previous copy into the new one. Whatever would replace a file there
/// goes into a folder of its own. Gives that folder and the number of files that could not be moved.
fn settle(from:&Path,list:&[PathBuf],to:&Path,rooms:Rooms)->(Option<PathBuf>,usize){
    // Nothing goes through a folder that leads out of the copy.
    let clear=|dst:&Path|dst.ancestors().skip(1).take_while(|p|p.starts_with(to)).all(|p|!redirect(p));
    let place=|src:&Path,dst:&Path|clear(dst)&&dst.parent().is_some_and(|p|fs::create_dir_all(p).is_ok())&&rename(src,dst).is_ok();
    let Some(aside)=(1..1000).map(|n|if n==1{to.join(KEPT)}else{to.join(format!("{KEPT} ({n})"))}).find(|p|!present(p)) else{return (None,list.len())};
    let (mut used,mut left)=(false,0);
    for name in list{
        let (src,dst)=(from.join(name),to.join(name));
        if !clear(&dst){left+=1;continue}
        // The list of another mod manager would switch the new parts off again.
        // Preserve edited unselected files outside the live collision and script paths.
        let k=logical(&name.to_string_lossy());
        let inactive=rooms==Rooms::Existing && ROOM_FILES.contains(&k.as_str());
        if !inactive && k!="mods/plugins.json"&&(alike(&src,&dst)||!present(&dst)&&place(&src,&dst)){continue}
        if place(&src,&aside.join(name)){used=true}else{left+=1}
    }
    (used.then_some(aside),left)
}
/// Removes a tree of empty folders. A folder that holds anything stays.
fn hollow(p:&Path){
    if redirect(p){return}
    if let Ok(d)=fs::read_dir(p){for e in d.flatten(){if e.file_type().is_ok_and(|t|t.is_dir()){hollow(&e.path())}}}
    let _=fs::remove_dir(p);
}
fn icon_path(icon:&Shortcut)->Option<PathBuf>{
    let p=desktop().ok()?.join(format!("{}.lnk",icon.name));
    if !redirect(&p)&&p.metadata().is_ok_and(|m|m.len()<1<<20) && fs::read(&p).is_ok_and(|x|hash(&x)==icon.sha256) {Some(p)}else{None}
}
fn plan(w:&Work,m:&mut Manifest)->R<Plan>{
    let o=&w.o;
    w.step("start",(1,1),0,1,"Checking your game folders")?;
    let game=dir(&o.game)?;
    let to=target(&o.to)?;
    let data=data_dir(&game)?;
    if overlaps(&game,&to)||overlaps(&data,&to){return Err("Choose a folder outside the original game and its data.".into())}
    let parent=to.parent().ok_or(PERM)?;
    let old=if existing(&to){Some(marker(&to)?)}else{None};
    let rooms=choose(o.rooms,old.as_ref());
    m.select(rooms);
    if o.action==Action::Update && old.is_none(){return Err(WRONG.into())}
    if old.is_some()&&o.action==Action::Install{return Err("Choose Update to refresh the existing copy.".into())}
    if to.exists()&&old.is_none()&&fs::read_dir(&to).map_err(|_|PERM)?.next().is_some(){
        return Err("Choose an empty folder or a new folder for the copy.".into())
    }
    if let Some(prev)=&old{
        if overlaps(&to,&prev.source)||overlaps(&to,&prev.data){return Err(WRONG.into())}
    }
    stopped(&game,&to)?;
    check_game(&game,&data,&m.settings)?;
    let (vol,links_allowed,free)=volume(parent)?;
    if o.no_links || !links_allowed{return Err("Choose a drive that supports hard links, such as an NTFS drive.".into())}
    if vol!=volume(&data)?.0{return Err("Choose a folder on the drive that holds the game data.".into())}
    access(parent,FILE_ADD_SUBDIRECTORY).map_err(|_|PERM)?;
    if to.exists(){access(&to,DELETE).map_err(|_|PERM)?;}
    let source=if old.is_some(){&to}else{&game};
    let cfg=config(source,&game,&m.settings)?;
    let mods=active(source,&m.settings)?;
    let icon=if o.icon{
        let desk=desktop()?;
        if [&game,&data,&to].iter().any(|p|inside(&desk,p)){return Err("Turn off the desktop shortcut before installing.".into())}
        access(&desk,FILE_ADD_FILE|FILE_ADD_SUBDIRECTORY).map_err(|_|"Turn off the desktop shortcut and try again.")?;
        let p=desk.join(format!("{}.lnk",m.settings.icon));
        if present(&p)&&old.as_ref().and_then(|x|x.icon.as_ref()).and_then(icon_path).as_ref()!=Some(&p){
            return Err("Move the existing desktop shortcut or turn off the shortcut option.".into())
        }
        Some(p)
    }else{None};
    w.step("start",(2,2),0,1,"Counting game files")?;
    let (links,copies)=inventory(&game,&data,&to,old.as_ref(),m,vol!=volume(&game)?.0,w)?;
    let need=m.entries.iter().map(|e|e.size as u64).sum::<u64>()+
        copies.iter().map(|e|e.len).sum::<u64>()+cfg.len() as u64+mods.len() as u64+
        (m.entries.len()+links.len()+copies.len()) as u64*4096+(16<<20)+(m.settings.reserve_mb<<20);
    {let mut s=w.status.lock().unwrap();s.need=need;s.free=free;}
    if o.low_space||free<need{return Err(SPACE.into())}
    if old.is_some()&&o.action==Action::Update{check_delete(&to)?}
    Ok(Plan{rooms,game,data,to,previous:old,links,copies,cfg,mods,icon,need,free})
}
fn preflight(w:&Work,pack:&mut Pack,p:&Plan)->R<()>{
    let entries=&pack.manifest.entries;
    let count=entries.iter().map(|e|e.originals.len()).sum();
    let mut n=0;
    for (i,e) in entries.iter().enumerate(){
        w.step("pack",(3,8),i,entries.len(),"Checking phoenix.pack")?;
        payload(&mut pack.file,e)?;
    }
    for e in entries {
        for b in &e.originals{
            w.step("originals",(8,13),n,count,"Checking the original game files")?;
            original(&p.game,&p.data,b,unchanged)?;
            n+=1;
        }
    }
    w.alive()
}

fn io_error(path:&str)->String{format!("Close any program using {path} and check the free space on the drive.")}
fn written(f:&File,path:&str)->R<u64>{f.metadata().map(|m|m.last_write_time()).map_err(|_|io_error(path))}
fn stream(w:&Work,src:&mut File,mut dst:Option<&mut File>,buf:&mut [u8],name:&str)->R<(u64,String)>{
    let mut sum=Sha256::new();
    let mut size=0;
    loop{
        w.alive()?;
        let n=src.read(buf).map_err(|_|io_error(name))?;
        if n==0{break}
        if let Some(out)=dst.as_mut(){out.write_all(&buf[..n]).map_err(|_|io_error(name))?}
        sum.update(&buf[..n]);
        size+=n as u64;
    }
    Ok((size,format!("{:x}",sum.finalize())))
}
fn create_parent(file:&Path)->R<()>{
    fs::create_dir_all(file.parent().ok_or(PERM)?).map_err(|_|PERM.to_owned())
}
fn fresh(w:&Work,root:&Path,name:&str,kind:&str,data:&[u8])->R<Record>{
    let dest=root.join(name);
    create_parent(&dest)?;
    // The planner excluded both names, including any .rz twin. All file
    // writes use CREATE_NEW, and publication never replaces a destination.
    let tmp=root.join(".phoenix-new");
    let mut file=File::create_new(&tmp).map_err(|_|io_error(name))?;
    file.write_all(data).and_then(|_|file.sync_all()).map_err(|_|io_error(name))?;
    drop(file);
    let mut check=retry(||File::open(&tmp)).map_err(|_|io_error(name))?;
    let (size,sha256)=stream(w,&mut check,None,&mut vec![0;1<<20],name)?;
    let time=written(&check,name)?;
    drop(check);
    if size!=data.len() as u64||sha256!=hash(data){return Err(io_error(name))}
    rename(&tmp,&dest)?;
    Ok(Record{path:name.into(),kind:kind.into(),size,time,sha256})
}
fn parallel(w:&Work,stage:&str,span:(u32,u32),label:&str,items:&[Item],root:&Path)->R<Vec<Record>>{
    let index=AtomicUsize::new(0);
    let stop=AtomicBool::new(false);
    let error=Mutex::new(None);
    let output=Mutex::new(Vec::with_capacity(items.len()));
    let run=||->R<()>{
        let mut buf=vec![0;2<<20];
        while !stop.load(Ordering::Relaxed){
            let i=index.fetch_add(1,Ordering::Relaxed);
            let Some(item)=items.get(i) else {break};
            w.step(stage,span,i,items.len(),label)?;
            let path=&item.name;
            let dst=root.join(path);
            let err=||io_error(path);
            if stage=="links"{
                fs::hard_link(&item.src,&dst).map_err(|e|if e.raw_os_error()==Some(5){
                    format!("Windows does not let Setup share {path}. Use a game folder where you may change files, outside Program Files.")
                }else{format!("Check that {path} is readable and on the same drive as the copy.")})?;
                continue
            }
            let (size,time,sha256)=if stage=="copies"{
                let mut f=preserved(&item.src).map_err(|e|blocked(&item.src,&e).unwrap_or_else(err))?;
                let mut d=File::create_new(&dst).map_err(|_|err())?;
                let input=stream(w,&mut f,Some(&mut d),&mut buf,path)?;
                if key(path).starts_with("player/"){d.sync_all().map_err(|_|err())?}
                drop(d);
                let mut check=retry(||File::open(&dst)).map_err(|_|err())?;
                let back=stream(w,&mut check,None,&mut buf,path)?;
                if back!=input{return Err(err())}
                (back.0,written(&check,path)?,back.1)
            }else{
                // The same number on the same volume proves that both names lead to one file.
                let look=|p:&Path|access(p,FILE_READ_ATTRIBUTES).map_err(|_|err());
                let (f,src)=(look(&dst)?,look(&item.src)?);
                if identity(&src).map_err(|_|err())?!=identity(&f).map_err(|_|err())?{return Err(err())}
                (f.metadata().map_err(|_|err())?.len(),written(&f,path)?,String::new())
            };
            output.lock().unwrap().push(Record{path:path.clone(),size,time,sha256,kind:if item.own{"own"}else if item.copy{"copy"}else{"link"}.into()});
        }
        Ok(())
    };
    std::thread::scope(|s|{
        let worker=||if let Err(e)=run(){
            stop.store(true,Ordering::Relaxed);
            error.lock().unwrap().get_or_insert(e);
        };
        for _ in 1..threads().min(items.len()){s.spawn(worker);}
        worker();
    });
    if let Some(e)=error.into_inner().unwrap(){return Err(e)}
    Ok(output.into_inner().unwrap())
}
fn build(w:&Work,pack:&mut Pack,p:&Plan,stage:&Path)->R<Vec<Record>>{
    let mut dirs=HashSet::new();
    for i in p.links.iter().chain(&p.copies){
        if let Some(parent)=Path::new(&i.name).parent(){dirs.insert(parent);}
    }
    dirs.insert(Path::new("player"));
    dirs.insert(Path::new("generated/shaders"));
    for d in dirs{w.alive()?;fs::create_dir_all(stage.join(d)).map_err(|_|PERM)?;}
    parallel(w,"links",(13,30),"Linking the game files",&p.links,stage)?;
    let mut records=parallel(w,"copies",(30,60),"Copying the program, saves and shaders",&p.copies,stage)?;
    records.push(fresh(w,stage,"generated/play.cfg","settings",&p.cfg)?);
    records.push(fresh(w,stage,"mods/active.txt","settings",&p.mods)?);
    let entries=&pack.manifest.entries;
    for (i,e) in entries.iter().enumerate(){
        w.step("remake",(60,92),i,entries.len(),"Building the new files")?;
        let mut base=Vec::with_capacity(e.originals.iter().map(|b|b.size).sum());
        for b in &e.originals{
            let src=original(&p.game,&p.data,b,unchanged)?;
            base.extend_from_slice(&src);
        }
        let result=restore(&mut pack.file,e,base)?;
        let r=fresh(w,stage,&e.path,"remake",&result)?;
        if r.sha256!=e.sha256{return Err(io_error(&e.path))}
        records.push(r);
    }
    records.extend(parallel(w,"verify",(92,97),"Checking the finished copy",&p.links,stage)?);
    records.sort_unstable_by(|a,b|a.path.cmp(&b.path));
    Ok(records)
}
// Only created by a successful create_dir. Never adopt an existing folder.
// Its number on the drive tells whether the folder of that name is still the one that was made.
struct Scratch(Option<PathBuf>,(u32,u32,u32));
fn number(p:&Path)->Option<(u32,u32,u32)>{access(p,FILE_READ_ATTRIBUTES).and_then(|f|identity(&f)).ok()}
impl Scratch {
    fn make(parent:&Path,kind:&str)->R<Self>{
        let p=sibling(parent,kind);
        fs::create_dir(&p).map_err(|_|PERM)?;
        let Some(n)=number(&p) else{let _=fs::remove_dir(&p);return Err(PERM.into())};
        Ok(Self(Some(p),n))
    }
    fn path(&self)->&Path{self.0.as_deref().unwrap()}
    fn clean(&mut self)->R<()>{
        if let Some(p)=self.0.take(){
            if number(&p)!=Some(self.1)||purge(&p).is_err(){return Err(format!("Close open files and remove the temporary folder left at {}.",display(&p)))}
        }
        Ok(())
    }
}
impl Drop for Scratch{fn drop(&mut self){let _=self.clean();}}
fn sibling(parent:&Path,kind:&str)->PathBuf{
    let n=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    parent.join(format!(".phoenix-{kind}-{}-{n:x}",std::process::id()))
}
struct Moves(Vec<(PathBuf,PathBuf)>);
impl Moves{
    fn take(&mut self,from:&Path,to:&Path)->R<()>{
        rename(from,to)?;
        self.0.push((from.to_owned(),to.to_owned()));
        Ok(())
    }
    fn rollback(&mut self)->R<()>{
        while let Some((from,to))=self.0.pop(){
            rename(&to,&from).map_err(|_|format!("Close open files and restore the backup left at {}.",display(&to)))?;
        }
        Ok(())
    }
}
impl Drop for Moves{fn drop(&mut self){let _=self.rollback();}}
/// Nothing in the folder is needed any more. Its new name and the proof in it tell a later run that it may go.
fn discard(p:&Path,to:&Path,description:&str)->String{
    // An empty folder that the player had chosen has no proof, and only an empty one goes this way.
    if !signed(p,to){return if fs::remove_dir(p).is_ok(){String::new()}else{format!(" Remove the {description} left at {}.",display(p))}}
    let gone=sibling(p.parent().unwrap_or(p),"trash");
    if rename(p,&gone).is_ok(){finish(&gone,description)}else{finish(p,description)}
}
fn finish(p:&Path,description:&str)->String{
    if purge(p).is_err(){format!(" Close open files and remove the {description} left at {}.",display(p))}else{String::new()}
}
fn install(w:&Work,pack:&mut Pack,p:Plan)->R<String>{
    let parent=p.to.parent().ok_or(PERM)?;
    let mut stage=Scratch::make(parent,"new")?;
    let mut desktop_stage=None;
    let outcome=(||->R<String>{
        let first=fresh(w,stage.path(),PROOF,"log",proof(&p.to).as_bytes())?;
        let mut records=build(w,pack,&p,stage.path())?;
        records.push(first);
        let settings=&pack.manifest.settings;
        let previous_icon=p.previous.as_ref().and_then(|o|o.icon.as_ref()).and_then(icon_path);
        let mut info=None;
        if let Some(dest)=&p.icon{
            let dir=Scratch::make(dest.parent().ok_or(PERM)?,"link")?;
            let tmp=dir.path().join("new.lnk");
            shortcut(&tmp,&p.to)?;
            let data=fs::read(&tmp).map_err(|_|"Turn off the desktop shortcut and try again.")?;
            if data.len()<76 || !data.starts_with(&[76,0,0,0]){return Err("Turn off the desktop shortcut and try again.".into())}
            info=Some(Shortcut{name:settings.icon.clone(),sha256:hash(&data)});
            desktop_stage=Some(dir);
        }
        let report=format!("{} {}\r\nSource {}\r\nData {}\r\nDestination {}\r\nVerified {} files, including {} hard links and {} writable copies.\r\nRequired {} bytes including reserve. Available {} bytes.\r\nPrepared in {:.2} seconds.\r\n",
            settings.name,settings.version,display(&p.game),display(&p.data),display(&p.to),records.len(),p.links.len(),p.copies.len(),p.need,p.free,w.start.elapsed().as_secs_f64());
        records.push(fresh(w,stage.path(),LOG,"log",report.as_bytes())?);
        let installed=Installed{rooms:p.rooms,format:OWNER.into(),version:settings.version.clone(),folder:p.to.clone(),
            source:p.game.clone(),data:p.data.clone(),icon:info,files:records};
        let json=serde_json::to_vec(&installed).map_err(|_|PERM)?;
        // `receipt` reads no longer list than this.
        if json.len()>LIST{return Err("There are too many files in the mods folder. Move large collections of loose files out of the game first.".into())}
        fresh(w,stage.path(),MARK,"receipt",&json)?;
        let mine=if let Some(prev)=&p.previous{
            w.step("own",(98,98),0,1,OWN)?;
            personal(w,&p.to,&prev.files,false)?
        }else{vec![]};
        stopped(&p.game,&p.to)?;
        check_game(&p.game,&p.data,settings)?;
        w.commit()?;
        let mut moves=Moves(vec![]);
        let old=sibling(parent,"previous");
        let mut have_old=false;
        let mut icon_old=None;
        let publish=(||->R<()>{
            if present(&p.to){
                if redirect(&p.to){return Err(WRONG.into())}
                if p.previous.is_some(){marker(&p.to)?;}
                else if fs::read_dir(&p.to).map_err(|_|PERM)?.next().is_some(){return Err("Choose an empty folder.".into())}
                if p.previous.is_some(){sign(&p.to,&p.to)?}
                moves.take(&p.to,&old)?;have_old=true;
            }else if p.previous.is_some(){return Err(WRONG.into())}
            moves.take(stage.path(),&p.to)?;
            if let Some(prev)=previous_icon {
                if [&p.game,&p.data,&p.to].iter().any(|r|inside(&prev,r)){return Err(PERM.into())}
                let back=sibling(prev.parent().ok_or(PERM)?,"icon");
                moves.take(&prev,&back)?;
                icon_old=Some(back);
            }
            if let (Some(dir),Some(dest))=(&desktop_stage,&p.icon){moves.take(&dir.path().join("new.lnk"),dest)?;}
            Ok(())
        })();
        if let Err(e)=publish {moves.rollback()?;return Err(e)}
        moves.0.clear();
        stage.0=None;
        let mut msg=if p.previous.is_some(){"Your copy has been updated."}else{"Your copy is ready to play."}.to_string();
        if have_old{
            let (aside,left)=settle(&old,&mine,&p.to,p.rooms);
            if let Some(d)=aside{msg+=&format!(" Files that you had changed are now in {}.",display(&d))}
            if left>0{msg+=&format!(" Move {left} of your own files that are still left at {}.",display(&old))}
            else{msg+=&discard(&old,&p.to,"previous copy")}
        }
        if let Some(back)=icon_old{msg+=&finish(&back,"previous shortcut")}
        Ok(msg)
    })();
    stage.clean()?;
    if let Some(mut d)=desktop_stage{d.clean()?;}
    outcome
}
fn remove(w:&Work)->R<String>{
    let to=target(&w.o.to)?;
    let m=marker(&to)?;
    stopped(&m.source,&to)?;
    w.step("remove",(5,5),0,1,OWN)?;
    let mine=personal(w,&to,&m.files,false)?;
    w.step("remove",(12,12),0,1,"Checking the copy")?;
    check_delete(&to)?;
    let parent=to.parent().ok_or(PERM)?;
    let beside=|what:&str|{
        let name=to.file_name().unwrap().to_string_lossy();
        (1..1000).map(|i|to.with_file_name(if i==1{format!("{name} - {what}")}else{format!("{name} - {what} ({i})")}))
            .find(|p|!present(p)).filter(|p|!overlaps(p,&m.source)&&!overlaps(p,&m.data))
            .ok_or("Move your saves to a safe folder before removing this copy.")
    };
    let player=to.join("player");
    let keep=!w.o.delete_saves&&present(&player);
    if keep&&(redirect(&player)||!player.is_dir()){return Err("Move your saves to a safe folder before removing this copy.".into())}
    let (saves,files)=(beside("saves")?,beside("my files")?);
    let trash=sibling(parent,"remove");
    let icon=m.icon.as_ref().and_then(icon_path);
    let mut backup=None;
    let mut moves=Moves(vec![]);
    w.commit()?;
    // The saves go last. Until then an interrupted run can put the whole copy back.
    let res=(||->R<()>{
        sign(&to,&to)?;
        moves.take(&to,&trash)?;
        for name in &mine{
            let dst=files.join(name);
            create_parent(&dst)?;
            moves.take(&trash.join(name),&dst)?;
        }
        if let Some(prev)=icon{
            if [&m.source,&m.data,&to].iter().any(|p|inside(&prev,p)){return Err(PERM.into())}
            let back=sibling(prev.parent().ok_or(PERM)?,"icon");
            moves.take(&prev,&back)?;
            backup=Some(back);
        }
        if keep{moves.take(&trash.join("player"),&saves)?;}
        Ok(())
    })();
    if let Err(e)=res{
        let undone=moves.rollback();
        hollow(&files);
        undone?;
        return Err(e)
    }
    moves.0.clear();
    let mut msg="Copy removed.".to_string();
    if keep{msg+=&format!(" Your saves are in {}.",display(&saves))}
    if !mine.is_empty(){msg+=&format!(" Files that you had added or changed are in {}.",display(&files))}
    msg+=&discard(&trash,&to,"removed copy");
    if let Some(back)=backup{msg+=&finish(&back,"previous shortcut")}
    Ok(msg)
}
/// Folders that an interrupted run left beside the copy. What was only half made or already emptied goes, but only
/// with the proof that Setup made it for this copy. A copy that had been moved out of the way comes back, or gives
/// its last files to the new one.
fn recover(w:&Work)->R<()>{
    let to=target(&w.o.to)?;
    let parent=to.parent().ok_or(PERM)?;
    let mut back=vec![];
    for e in fs::read_dir(parent).map_err(|_|PERM)?.flatten(){
        let name=e.file_name().to_string_lossy().into_owned();
        let Some((kind,rest))=name.strip_prefix(".phoenix-").and_then(|s|s.split_once('-')) else{continue};
        let Some(pid)=rest.split_once('-').filter(|(_,n)|!n.is_empty()&&n.bytes().all(|c|c.is_ascii_hexdigit()))
            .and_then(|(pid,_)|pid.parse().ok()) else{continue};
        let p=e.path();
        if lower(&p)==lower(&to)||redirect(&p)||!p.is_dir(){continue}
        match kind{
            "trash" if signed(&p,&to)=>{let _=purge(&p);}
            "new" if !running(pid)&&signed(&p,&to)=>{let _=purge(&p);}
            // The list of files may still name the folder that the copy had before it was renamed.
            "previous"|"remove" if signed(&p,&to)&&receipt(&p).is_ok()=>back.push(p),
            _=>()
        }
    }
    let Some(p)=back.pop() else{return Ok(())};
    if !back.is_empty(){return Err(format!("Keep the newest and move away the other old copies that are left at {}.",display(parent)))}
    if existing(&to){
        if marker(&to).is_err()||!signed(&to,&to){
            return Err(format!("Move the older copy that is left at {} to another folder and start again.",display(&p)))
        }
        // Here the saves are compared as well: the new copy may have been played since.
        let (aside,left)=settle(&p,&personal(w,&p,&receipt(&p)?.files,true)?,&to,marker(&to)?.rooms);
        if left>0{return Err(format!("Move {left} of your own files that are still left at {}.",display(&p)))}
        discard(&p,&to,"previous copy");
        return match aside{
            Some(d)=>Err(format!("An earlier run was interrupted. Files that you had changed were left at {}. Start again now.",display(&d))),
            None=>Ok(()),
        }
    }
    if present(&to){fs::remove_dir(&to).map_err(|_|format!("Choose an empty folder. An older copy is left at {}.",display(&p)))?}
    let leaving=p.file_name().is_some_and(|n|n.to_string_lossy().starts_with(".phoenix-remove-"));
    rename(&p,&to)?;
    if leaving{return Err(format!("Removing was interrupted. The copy is back at {}. Your saves and files may already be in the folders beside it. Choose Remove again to finish.",display(&to)))}
    Err(format!("An earlier run was interrupted. Your copy is back and complete, left at {}. Start again now.",display(&to)))
}
pub fn run(w:&Work)->R<String>{
    if w.o.action!=Action::Check{recover(w)?}
    if w.o.action==Action::Remove{return remove(w)}
    let mut pack=Pack::open(&pack_path())?;
    let p=plan(w,&mut pack.manifest)?;
    preflight(w,&mut pack,&p)?;
    if w.o.action==Action::Check{return Ok("All checks passed.".into())}
    install(w,&mut pack,p)
}



pub fn estimate(w:&Work)->R<()>{
    let mut pack=Pack::open(&pack_path())?;
    plan(w,&mut pack.manifest)?;
    Ok(())
}
pub fn play(folder:&Path)->R<()>{
    let to=target(folder)?;
    let m=marker(&to)?;
    let exe=to.join("rac3-play.exe");
    let msg="Update this copy before playing.";
    let r=m.files.iter().find(|r|key(&r.path)=="rac3-play.exe").ok_or(msg)?;
    if redirect(&exe)||!exe.metadata().is_ok_and(|s|s.len()==r.size){return Err(msg.into())}
    std::process::Command::new(exe).current_dir(to).spawn().map_err(|_|"Close the game or update your copy and try again.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receipt_roundtrip_and_overrides(){
        let mut m:Installed=serde_json::from_str(r#"{"format":"test","version":"1","source":"a","data":"b","folder":"c","icon":null,"files":[]}"#).unwrap();
        assert_eq!(choose(None,None),Rooms::All);
        assert_eq!(choose(None,Some(&m)),Rooms::All);
        assert_eq!(choose(Some(Rooms::Existing),Some(&m)),Rooms::Existing);
        m.rooms=Rooms::Existing;
        m=serde_json::from_slice(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(choose(None,Some(&m)),Rooms::Existing);
        assert_eq!(choose(Some(Rooms::All),Some(&m)),Rooms::All);
    }
    #[test]
    fn active_round_trip(){
        let root=std::env::temp_dir().join(format!("phoenix-choice-{}",std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("mods")).unwrap();
        let list=root.join("mods/active.txt");
        fs::write(&list,"# my note\nPHOENIX-ROOM\n# phoenix-room\nother\nphoenix-remake\nPHOENIX-REMAKE\n").unwrap();
        let mut s=Settings::default_file();
        s.mods.retain(|m|m!="phoenix-room");
        let off=String::from_utf8(active(&root,&s).unwrap()).unwrap();
        assert_eq!(off,"# my note\r\nother\r\nphoenix-remake\r\n");
        fs::write(&list,off).unwrap();
        let on=String::from_utf8(active(&root,&Settings::default_file()).unwrap()).unwrap();
        assert_eq!(on.lines().filter(|s|*s=="phoenix-room").count(),1);
        assert!(on.contains("other\r\nphoenix-remake"));
        fs::remove_file(list).unwrap();
        fs::remove_dir(root.join("mods")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
