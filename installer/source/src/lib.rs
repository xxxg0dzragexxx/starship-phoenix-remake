// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared, versioned Phoenix package format. All lengths refer to bytes.
pub mod slim;
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,HashSet},fs::{self,File},io::{Read,Seek,SeekFrom},path::{Path,PathBuf},sync::atomic::{AtomicUsize,Ordering}};
use std::os::windows::fs::MetadataExt;

pub type R<T> = Result<T,String>;
pub const MAGIC: &[u8;8]=b"PHXPK002";
pub const LIMIT: usize=768<<20;
pub const BAD: &str="Download phoenix.pack again and put the complete file beside Setup.";
pub const NOTICE: &str="Phoenix and RAC-RS 3 RACSLIM1 codec - GNU General Public License version 3";
static COUNT: AtomicUsize=AtomicUsize::new(6);
pub fn set_threads(n:usize) { COUNT.store(n.clamp(1,6),Ordering::Relaxed); }
pub fn threads()->usize { COUNT.load(Ordering::Relaxed) }
pub fn hash(data:&[u8])->String {format!("{:x}",Sha256::digest(data))}
pub fn key(path:&str)->String {path.replace('\\',"/").to_lowercase()}
pub fn logical(s:&str)->String {
    let k=key(s); k.strip_suffix(".rz").unwrap_or(&k).to_owned()
}
pub fn reparse(md:&fs::Metadata)->bool {md.file_attributes() & 0x400 !=0}
pub fn safe_part(n:&str)->bool {
    let stem=n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    !n.is_empty() && !n.ends_with([' ','.']) && n.encode_utf16().count()<=255
    && !n.chars().any(|c| c<' '||"<>:\"/\\|?*".contains(c))
    && !matches!(stem.as_str(),"CON"|"NUL"|"PRN"|"AUX"|"CONIN$"|"CONOUT$")
    && !((stem.starts_with("COM")||stem.starts_with("LPT")) &&
         stem[3..].chars().count()==1 && stem[3..].contains(|c:char| c.is_numeric()))
}
pub fn safe_path(s:&str)->bool {s.len()<30000 && s.split('/').all(safe_part)}
pub fn valid_hash(s:&str)->bool {s.len()==64 && s.bytes().all(|c|c.is_ascii_hexdigit())}

#[derive(Clone,Serialize,Deserialize)]
pub struct Settings {
    pub name:String, pub version:String, pub game_versions:Vec<String>,
    #[serde(default)] pub extra_originals:BTreeMap<String,Vec<String>>,
    pub set:BTreeMap<String,String>, pub mods:Vec<String>, pub reserve_mb:u64,
    pub folder:String, pub icon:String, pub banner:String, pub texts:BTreeMap<String,String>,
}
impl Settings {
    pub fn default_file()->Self {serde_json::from_str(include_str!("../../settings.json")).unwrap()}
    pub fn validate(&self)->bool {
        let line=|s:&str| !s.is_empty() && !s.contains(['\r','\n','\0']);
        line(&self.name) && line(&self.version) && !self.game_versions.is_empty()
        && self.set.iter().all(|(k,v)| !k.is_empty() && k.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_') && line(v))
        && self.extra_originals.iter().all(|(name,bases)|safe_path(name)&&!bases.is_empty()&&bases.len()<=15&&bases.iter().all(|p|safe_path(p)))
        && self.mods.iter().all(|s|safe_part(s)) && safe_part(&self.folder) && safe_part(&self.icon)
        && (self.banner.is_empty()||safe_path(&self.banner)) && self.reserve_mb < 1<<32
    }
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Base {pub path:String,pub sha256:String,pub size:usize}
#[derive(Clone,Serialize,Deserialize)]
pub struct Entry {
    // None is shared. The two variants can have different bytes at one logical path.
    pub rooms:Option<Rooms>,
    pub path:String, pub kind:String, pub size:usize, pub sha256:String,
    pub originals:Vec<Base>, pub offset:u64, pub length:usize, pub codec:String,
    pub payload_sha256:String, pub stride:usize, pub bias:u8,
    // Rows of offset and length in the joined originals. Laid end to end they are the reference of the
    // difference, so a file whose parts moved still goes into the package as a difference only.
    #[serde(default,skip_serializing_if="Vec::is_empty")] pub pieces:Vec<[usize;2]>,
}
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq,Hash,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Rooms { #[default] All, Existing }

pub const ROOM_FILES:[&str;3]=[
    "data/phoenix/ground.txt","mods/phoenix-room/main.luau","mods/phoenix-room/omni-mod.json"
];

impl Entry {
    pub fn selected(&self,rooms:Rooms)->bool { self.rooms.is_none() || self.rooms==Some(rooms) }
}

#[derive(Serialize,Deserialize)]
pub struct Manifest {
    pub version:String,pub settings:Settings,pub entries:Vec<Entry>,pub notice:String
}
impl Manifest {
    /// Call once, after validating the entire physical stream, before planning a copy.
    pub fn select(&mut self,rooms:Rooms){
        self.entries.retain(|e|e.selected(rooms));
        if rooms==Rooms::Existing { self.settings.mods.retain(|id|id!="phoenix-room"); }
    }
    pub fn validate(&self,end:u64)->bool {
        if self.version!=self.settings.version || !self.settings.validate() || self.entries.is_empty(){return false}
        let mut at=16;
        let mut seen=HashSet::new();
        if !self.settings.mods.iter().any(|m|m=="phoenix-room")
            || !self.settings.mods.iter().any(|m|m=="phoenix-remake"){return false}
        let mut unique=HashSet::new();
        for e in &self.entries {
            let path=logical(&e.path);
            if !unique.insert((path.clone(),&e.sha256)){return false}
            for rooms in [Rooms::All, Rooms::Existing] {
                if e.selected(rooms) && !seen.insert((rooms,path.clone())) {return false}
            }
            if ROOM_FILES.contains(&path.as_str()) && e.rooms!=Some(Rooms::All){return false}
            if path.starts_with("mods/phoenix-room/") && !ROOM_FILES.contains(&path.as_str()){return false}
            if !safe_path(&e.path) || e.size>LIMIT || e.length>LIMIT+(8<<20)
              || e.offset!=at || !valid_hash(&e.sha256) || !valid_hash(&e.payload_sha256)
              || e.originals.iter().any(|b|!safe_path(&b.path)||!valid_hash(&b.sha256)||b.size>LIMIT)
              || matches!(path.split('/').next(),Some("player"|"phoenix-remake"))
              || matches!(path.as_str(),"generated/play.cfg"|"mods/active.txt") {return false}
            if !e.pieces.is_empty() && (e.kind!="delta" || !fits(&e.pieces,e.originals.iter().map(|b|b.size).sum(),e.size)) {return false}
            match e.kind.as_str() {
                "same" if e.originals.len()==1 && e.length==0 && e.codec=="none"
                    && e.originals[0].sha256==e.sha256 && e.originals[0].size==e.size => (),
                "delta" if (1..=16).contains(&e.originals.len()) && e.codec=="slim" && e.stride<=256
                    && e.originals.iter().map(|b|b.size).sum::<usize>()<=LIMIT => (),
                "whole" if e.originals.is_empty() && (e.codec=="slim" || (e.codec=="raw"&&e.length==e.size)) => (),
                _=>return false,
            }
            at+=e.length as u64;
        }
        // Only the ground and the two mod files can be absent from one tree.
        for (_,path) in &seen {
            if !ROOM_FILES.contains(&path.as_str()) && [Rooms::All,Rooms::Existing].iter()
                .any(|&r|!seen.contains(&(r,path.clone()))){return false}
        }
        for path in ROOM_FILES.into_iter().chain(["rac3-play.exe","data/phoenix/files.txt",
            "data/phoenix/remake.txt","data/phoenix/light.txt","mods/phoenix-remake/mod.json",
            "data/phoenix/pages/03/pages/pages.pack","data/maps/03/irradiance.bin","data/maps/03/room.rt",
            "data/packets/surfaces/winner19/03/lights.bin","data/packets/surfaces/winner19/03/clusters.bin"]) {
            if !seen.contains(&(Rooms::All,path.to_string())){return false}
        }
        for path in ["data/phoenix/remake.txt","data/phoenix/files.txt","data/maps/03/irradiance.bin",
            "data/phoenix/pages/03/pages/pages.pack","data/maps/03/room.rt",
            "data/packets/surfaces/winner19/03/lights.bin","data/packets/surfaces/winner19/03/clusters.bin"] {
            if !self.entries.iter().any(|e|logical(&e.path)==path && e.rooms==Some(Rooms::Existing)){return false}
        }
        at==end && self.settings.extra_originals.keys().all(|k|self.entries.iter().any(|e|e.path==*k&&e.kind=="delta"))
        && (self.settings.banner.is_empty() || self.entries.iter().any(|e|e.path==self.settings.banner&&e.rooms.is_none()&&e.kind=="whole"&&e.size<=32<<20))
    }
}
pub struct Pack {pub file:File,pub manifest:Manifest}
impl Pack {
    pub fn open(path:&Path)->R<Self>{
        use std::os::windows::fs::OpenOptionsExt;
        let mut f=File::options().read(true).share_mode(1).open(path).map_err(|_|BAD)?;
        let size=f.metadata().map_err(|_|BAD)?.len();
        let mut head=[0;16];
        f.read_exact(&mut head).map_err(|_|BAD)?;
        let at=u64::from_le_bytes(head[8..].try_into().unwrap());
        if &head[..8]!=MAGIC || at<16 || size<48 || at>size-32 || size-at>32<<20 {return Err(BAD.into())}
        let mut json=vec![0;(size-at-32) as usize];
        let mut sum=[0;32];
        f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut json)).and_then(|_| f.read_exact(&mut sum)).map_err(|_|BAD)?;
        if Sha256::new().chain_update(head).chain_update(&json).finalize()[..]!=sum {return Err(BAD.into())}
        let manifest:Manifest=serde_json::from_slice(&json).map_err(|_|BAD)?;
        if !manifest.validate(at){return Err(BAD.into())}
        Ok(Self{file:f,manifest})
    }
}
pub fn payload(f:&mut File,e:&Entry)->R<Vec<u8>> {
    let mut buf=vec![0;e.length];
    f.seek(SeekFrom::Start(e.offset)).and_then(|_|f.read_exact(&mut buf)).map_err(|_|BAD)?;
    if hash(&buf)!=e.payload_sha256 {return Err(BAD.into())}
    Ok(buf)
}
pub fn decode(d:&[u8])->R<Vec<u8>>{
    let (x,crc)=slim::decode(d).map_err(|_|BAD)?;
    if slim::sum(&x)!=crc {return Err(BAD.into())}
    Ok(x)
}
pub fn read_original(root:&Path,name:&str)->R<Vec<u8>>{
    read_original_with(root,name,|p|fs::read(p))
}
fn read_original_with(root:&Path,name:&str,load:fn(&Path)->std::io::Result<Vec<u8>>)->R<Vec<u8>>{
    let p=root.join(name);
    let plain=p.is_file();
    let file=if plain {p} else {slim::small(&p)};
    let msg=||format!("Repair {} in the RAC-RS Launcher and try again.",name);
    let md=fs::symlink_metadata(&file).map_err(|_|msg())?;
    if !md.is_file()||reparse(&md)||md.len()> (LIMIT+(8<<20)) as u64{return Err(msg())}
    let bytes=load(&file).map_err(|_|msg())?;
    if plain {Ok(bytes)} else {decode(&bytes).map_err(|_|msg())}
}
pub fn original(game:&Path,data:&Path,b:&Base,load:fn(&Path)->std::io::Result<Vec<u8>>)->R<Vec<u8>>{
    let (r,n)=match b.path.strip_prefix("data/"){Some(n)=>(data,n),None=>(game,b.path.as_str())};
    let msg=||format!("Repair {} in the RAC-RS Launcher and try again.",b.path);
    let x=read_original_with(r,n,load).map_err(|_|msg())?;
    if x.len()!=b.size||hash(&x)!=b.sha256{return Err(msg())}
    Ok(x)
}
// Stride 0 follows the original with wraparound. Positive strides predict
// columns with the corresponding column in a single reference record.
pub fn predict(base:&[u8],stride:usize)->&[u8]{
    if base.is_empty(){&[0]}else if stride==0{base}else{&base[..stride.min(base.len())]}
}
pub fn fits(rows:&[[usize;2]],have:usize,want:usize)->bool{
    rows.len()<=1<<20 && have<=LIMIT && want<=LIMIT
    && rows.iter().all(|&[at,n]|n>0&&n<=want&&at<=have&&n<=have-at)
    && rows.iter().map(|r|r[1] as u64).sum::<u64>()==want as u64
}
pub fn arrange(base:Vec<u8>,rows:&[[usize;2]],size:usize)->R<Vec<u8>>{
    if rows.is_empty(){return Ok(base)}
    if !fits(rows,base.len(),size){return Err(BAD.into())}
    let mut out=Vec::with_capacity(size);
    for &[at,n] in rows{out.extend_from_slice(&base[at..at+n])}
    Ok(out)
}
pub fn restore(f:&mut File,e:&Entry,base:Vec<u8>)->R<Vec<u8>>{
    let base=arrange(base,&e.pieces,e.size)?;
    let x=if e.kind=="same" {base} else {
        let raw=payload(f,e)?;
        let mut d=if e.codec=="slim" {decode(&raw)?} else {raw};
        if e.kind=="delta" {
            let row=predict(&base,e.stride);
            for block in d.chunks_mut(row.len()){
                for (b,&p) in block.iter_mut().zip(row){*b=b.wrapping_add(p).wrapping_sub(e.bias)}
            }
        }
        d
    };
    if x.len()!=e.size||hash(&x)!=e.sha256{return Err(BAD.into())}
    Ok(x)
}
pub fn files(root:&Path)->R<Vec<(String,PathBuf)>> {
    fn walk(root:&Path,dir:&Path,out:&mut Vec<(String,PathBuf)>)->R<()>{
        for item in fs::read_dir(dir).map_err(|e|e.to_string())? {
            let item=item.map_err(|e|e.to_string())?;
            let p=item.path();
            let m=item.metadata().map_err(|e|e.to_string())?;
            if reparse(&m){return Err(format!("Remove the linked folder or file {} before packing.",p.display()))}
            if m.is_dir(){walk(root,&p,out)?}else{
                let name=p.strip_prefix(root).unwrap().to_str().ok_or("Invalid Unicode in a file name.")?.replace('\\',"/");
                if !safe_path(&name){return Err(format!("Invalid file name {name}."))}
                out.push((name,p));
            }
        }
        Ok(())
    }
    let mut out=vec![];walk(root,root,&mut out)?;
    out.sort_unstable_by(|a,b|a.0.cmp(&b.0));Ok(out)
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    fn sample()->Manifest{
        let settings=Settings::default_file();
        let mut entries=Vec::new();
        let mut at=16;
        let mut add=|path:&str,rooms:Option<Rooms>|{
            let sha=hash(&[if rooms==Some(Rooms::Existing){1}else{0}]);
            entries.push(Entry{path:path.to_string(),rooms,kind:"whole".into(),size:1,sha256:sha.clone(),
                originals:vec![],offset:at,length:1,codec:"raw".into(),payload_sha256:sha,stride:0,bias:0,pieces:vec![]});
            at+=1;
        };
        for path in ROOM_FILES{add(path,Some(Rooms::All))}
        for path in ["rac3-play.exe","data/phoenix/light.txt","mods/phoenix-remake/mod.json",settings.banner.as_str()]{
            add(path,None)
        }
        for path in ["data/phoenix/remake.txt","data/phoenix/files.txt","data/maps/03/irradiance.bin",
            "data/phoenix/pages/03/pages/pages.pack","data/maps/03/room.rt",
            "data/packets/surfaces/winner19/03/lights.bin","data/packets/surfaces/winner19/03/clusters.bin"] {
            add(path,Some(Rooms::All));
            add(path,Some(Rooms::Existing));
        }
        Manifest{version:settings.version.clone(),settings,entries,notice:NOTICE.into()}
    }
    #[test]
    fn project_both_trees(){
        for choice in [Rooms::All,Rooms::Existing] {
            let mut m=sample();
            assert!(m.validate(16+m.entries.len() as u64));
            m.select(choice);
            assert_eq!(m.settings.mods.len(),if choice==Rooms::All{2}else{1});
            assert_eq!(m.entries.len(),if choice==Rooms::All{14}else{11});
            assert_eq!(m.entries.iter().filter(|e|e.path=="rac3-play.exe").count(),1);
            assert_eq!(m.entries.iter().any(|e|e.path.ends_with("ground.txt")),choice==Rooms::All);
            let list=m.entries.iter().find(|e|e.path.ends_with("/files.txt")).unwrap();
            assert_eq!(list.rooms,Some(choice));
        }
    }
    #[test]
    fn reject_overlaps_gaps_and_duplicate_payloads(){
        let mut m=sample();
        let end=16+m.entries.len() as u64;
        m.entries[0].rooms=None;
        assert!(!m.validate(end));
        m.entries[0].rooms=Some(Rooms::All);
        m.entries.last_mut().unwrap().rooms=None;
        assert!(!m.validate(end));
        m.entries.last_mut().unwrap().rooms=Some(Rooms::Existing);
        m.entries.last_mut().unwrap().offset+=1;
        assert!(!m.validate(end));
        m.entries.last_mut().unwrap().offset-=1;
        m.entries.last_mut().unwrap().sha256=hash(&[0]);
        assert!(!m.validate(end));
    }
}
