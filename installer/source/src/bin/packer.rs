// SPDX-License-Identifier: GPL-3.0-or-later
use phoenix::*;
use std::{collections::BTreeMap,env,fs::{self,File},io::{self,Write,Seek,SeekFrom},path::{Path,PathBuf},time::Instant};
use sha2::{Sha256,Digest};

// Path in TREE -> (original file, rows of offset and length in it), read from --pieces.
type Pieces=BTreeMap<String,(String,Vec<[usize;2]>)>;
fn derived(name:&str)->bool {
    let k=logical(name);
    matches!(k.as_str(),
        "data/maps/03/room.rt"|"data/maps/03/irradiance.bin"|"data/sheet_tables/03.txt"|"data/sheet_tables/03/pieces.txt"|
        "data/studio_weather/0.rskin"|"data/studio_weather/1.rskin"|"data/studio_weather/2.rskin"|
        "data/studio_weather/3.rskin"|"data/studio_weather/film.wgsl"|"data/studio_weather/film_low.wgsl")
    || matches!(k.strip_prefix("data/packets/surfaces/winner19/03/"),Some("lights.bin"|"clusters.bin"|"packet.tsv"))
    || matches!(k.strip_prefix("data/sheet_tables/03/pieces/").and_then(|x|x.split('/').next()),
       Some("astra12"|"phoenix_column"|"phoenix_ring"|"troop_ship_out"|"leaf06"|"m4_ship_room"))
}

// All 64-byte offsets, not just aligned offsets. A fingerprint collision
// rejects a candidate conservatively, so it cannot let a match through.
fn rolls(bytes:&[u8])->impl Iterator<Item=u64>+'_ {
    const P:u64=0x100000001b3;
    const OUT:u64=P.wrapping_pow(64);
    let mut h=0u64;
    for &b in bytes.iter().take(63){h=h.wrapping_mul(P).wrapping_add(b as u64)}
    bytes.windows(64).enumerate().map(move |(i,w)|{
        h=h.wrapping_mul(P).wrapping_add(w[63] as u64);
        if i>0 {h=h.wrapping_sub(OUT.wrapping_mul(bytes[i-1] as u64))}
        let t=(h^(h>>31)).wrapping_mul(0x9e3779b97f4a7c15);
        (t^(t>>29))|1
    })
}
struct Guard(Vec<u64>);
impl Guard {
    fn new(src:&[u8])->Self {
        let cap=(src.len()*2+1).next_power_of_two();
        let mut table=vec![0;cap];
        for h in rolls(src) {
            let mut k=h as usize & (cap-1);
            while table[k]!=0 && table[k]!=h {k=(k+1)&(cap-1)}
            table[k]=h;
        }
        Self(table)
    }
    fn hit(&self,d:&[u8])->bool{
        let mask=self.0.len()-1;
        rolls(d).enumerate().any(|(i,h)|{
            let mut k=h as usize & mask;
            while self.0[k]!=0 {
                if self.0[k]==h {
                    let w=&d[i..i+64];
                    return !(1..=8).any(|s|w[s..]==w[..64-s])
                }
                k=(k+1)&mask;
            }
            false
        })
    }
}
fn slim_bytes(name:&str,x:&[u8])->R<Vec<u8>>{
    slim::encode(name,x.len(),threads(),&|at,n|Some(x[at..at+n].to_vec()))
        .ok_or_else(||format!("The codec did not round-trip {name}."))
}
fn difference(x:&[u8],src:&[u8],stride:usize,bias:u8,at:usize)->Vec<u8>{
    let row=predict(src,stride);
    let mut d=x.to_vec();
    let mut from=at%row.len();
    let mut rest=&mut d[..];
    while !rest.is_empty() {
        let n=rest.len().min(row.len()-from);
        let (chunk,next)=rest.split_at_mut(n);
        for (b,&p) in chunk.iter_mut().zip(&row[from..]){*b=b.wrapping_sub(p).wrapping_add(bias)}
        from=0; rest=next;
    }
    d
}
// SRC is the reference of the difference, TRUTH the original itself: nothing of it may show in the result.
fn delta(x:&[u8],src:&[u8],truth:&[u8],e:&mut Entry)->R<Vec<u8>> {
    let mut scores=Vec::new();
    for s in [0,4,12,16,24,32,40,48,64,96,128] {
        if s>0 && s>=src.len(){continue}
        let n=x.len().min(98304);
        let mut price=0;
        for at in if n==x.len(){vec![0]}else{vec![0,(x.len()-n)/2,x.len()-n]} {
            let d=difference(&x[at..at+n],src,s,157,at);
            price+=slim_bytes("probe",&d)?.len();
        }
        scores.push((price,s))
    }
    scores.sort();
    let name=e.path.rsplit('/').next().unwrap();
    // Keep the rolling table bounded even if a later release has a very large base.
    let small=truth.len()<=48<<20;
    let guard=small.then(||Guard::new(truth));
    for bias in [157,53,229,79,11,197] {
        for &(_,stride) in scores.iter().take(3) {
            let d=difference(x,src,stride,bias,0);
            if guard.as_ref().is_some_and(|g|g.hit(&d)){continue}
            let mut z=slim_bytes(name,&d)?;
            if name.starts_with("bank") {
                let b=slim_bytes("rows",&d)?;
                if b.len()<z.len(){z=b}
            }
            if let Some(g)=&guard { if g.hit(&z){continue} }
            else if (0..truth.len()).step_by(48<<20).any(|a|{
                let g=Guard::new(&truth[a..truth.len().min(a+(48<<20)+63)]);
                g.hit(&d)||g.hit(&z)
            }){continue}
            e.stride=stride;e.bias=bias;
            return Ok(z)
        }
    }
    Err(format!("No safe difference found for {}.",e.path))
}
fn make(path:String,file:&Path,base:&Path,offset:u64,settings:&Settings,pieces:&Pieces)->R<(Entry,Vec<u8>)>{
    if file.metadata().map_err(err)?.len()>LIMIT as u64 {return Err(format!("Split {path} into files below 768 MiB."))}
    let x=fs::read(file).map_err(err)?;
    let mut e=Entry{rooms:None,path,kind:"whole".into(),size:x.len(),sha256:hash(&x),originals:vec![],offset,
        length:0,codec:"slim".into(),payload_sha256:String::new(),stride:0,bias:0,pieces:vec![]};
    let more=settings.extra_originals.get(&e.path);
    let moved=pieces.get(&e.path);
    if moved.is_none()&&!derived(&e.path)&&logical(&e.path).ends_with(".rskin") {
        return Err(format!("{} builds on a file of the game. Name its original with --pieces.",e.path))
    }
    let z=if derived(&e.path)||more.is_some()||moved.is_some() {
        if e.path.ends_with(".rz"){return Err(format!("Use the unpacked file in TREE for {}.",e.path))}
        let from=moved.map_or(&e.path,|m|&m.0).clone();
        let mut src=read_original(base,&from)?;
        e.originals.push(Base{path:from,sha256:hash(&src),size:src.len()});
        // Multi-base entries use the same-name source followed by other
        // verified files in settings order. The scanner checks all of them.
        if let Some(paths)=more{
            for path in paths{
                let b=read_original(base,path)?;
                if src.len()+b.len()>LIMIT{return Err(format!("Combined originals too large for {}.",e.path))}
                e.originals.push(Base{path:path.clone(),sha256:hash(&b),size:b.len()});
                src.extend_from_slice(&b);
            }
        }
        if x==src && more.is_none() {e.kind="same".into();e.codec="none".into();vec![]}
        else if let Some((_,rows))=moved {
            e.kind="delta".into();e.pieces=rows.clone();
            let laid=arrange(src.clone(),rows,x.len()).map_err(|_|format!("The pieces of {} do not fit.",e.path))?;
            let equal=x.iter().zip(&laid).filter(|(a,b)|a==b).count();
            eprintln!("{}: {} pieces, {:.1} % taken from the original.",e.path,rows.len(),equal as f64*100./x.len().max(1) as f64);
            delta(&x,&laid,&src,&mut e)?
        }
        else {e.kind="delta".into();delta(&x,&src,&src,&mut e)?}
    } else {
        let name=e.path.rsplit('/').next().unwrap();
        let z=if x.starts_with(b"\x89PNG\r\n\x1a\n") || x.len()<48 {vec![]} else {slim_bytes(name,&x)?};
        if z.is_empty() || z.len()>=x.len(){e.codec="raw".into();x}else{z}
    };
    e.payload_sha256=hash(&z);e.length=z.len();Ok((e,z))
}
fn err(e:io::Error)->String{e.to_string()}
fn write(f:&mut File,tree:&Path,existing:&Path,base:&Path,settings:Settings,pieces:&Pieces)->R<()> {
    let mut m=Manifest{version:settings.version.clone(),settings,entries:vec![],notice:NOTICE.into()};
    f.write_all(&[0;16]).map_err(err)?;
    let mut at=16;
    println!("kind\tbytes\tpacked\tcodec\tstride\tbias\tpath");
    let mut other:BTreeMap<_,_>=files(existing)?.into_iter().collect();
    for (path,file) in files(tree)? {
        let peer=other.remove(&path);
        if peer.is_none()!=ROOM_FILES.contains(&logical(&path).as_str()){
            return Err(format!("Wrong room file set for {path}"))
        }
        let (mut e,z)=make(path.clone(),&file,base,at,&m.settings,pieces)?;
        let different=match &peer {
            None=>true,
            Some(p)=>p.metadata().map_err(err)?.len()!=e.size as u64 || hash(&fs::read(p).map_err(err)?)!=e.sha256
        };
        if different {e.rooms=Some(Rooms::All)}
        f.write_all(&z).map_err(err)?;
        println!("{}\t{}\t{}\t{}\t{}\t{}\t{}",e.kind,e.size,e.length,e.codec,e.stride,e.bias,e.path);
        at+=z.len() as u64;
        m.entries.push(e);
        drop(z);
        if let Some(p)=peer.filter(|_|different) {
            let (mut e,z)=make(path,&p,base,at,&m.settings,pieces)?;
            e.rooms=Some(Rooms::Existing);
            f.write_all(&z).map_err(err)?;
            println!("existing\t{}\t{}\t{}\t{}\t{}\t{}",e.size,e.length,e.codec,e.stride,e.bias,e.path);
            at+=z.len() as u64;
            m.entries.push(e);
        }
    }
    if !other.is_empty(){return Err("Unexpected extra files in the existing rooms tree.".into())}
    if let Some(p)=pieces.keys().find(|k|!m.entries.iter().any(|e|e.path==**k)){return Err(format!("--pieces names {p}, which is not in TREE."))}
    if !m.validate(at){return Err("Check paths, duplicate names, reserved files, settings and banner.".into())}
    let mut head=MAGIC.to_vec();head.extend(at.to_le_bytes());
    let json=serde_json::to_vec(&m).map_err(|e|e.to_string())?;
    if json.len()+32>32<<20 {return Err("Manifest too large.".into())}
    let sum=Sha256::new().chain_update(&head).chain_update(&json).finalize();
    f.write_all(&json).and_then(|_|f.write_all(&sum)).and_then(|_|f.seek(SeekFrom::Start(0)))
        .and_then(|_|f.write_all(&head)).and_then(|_|f.sync_all()).map_err(err)
}
fn pack()->R<()> {
    let mut a:Vec<_>=env::args_os().collect();
    if a.len()<8 || a[a.len()-2]!="--existing" {
        return Err("End the pack command with --existing EXISTING_TREE.".into())
    }
    let existing=fs::canonicalize(a.last().unwrap()).map_err(err)?;
    a.truncate(a.len()-2);
    let mut pieces=Pieces::new();
    if a.len()>=8&&a[a.len()-2]=="--pieces" {
        pieces=serde_json::from_slice(&fs::read(&a[a.len()-1]).map_err(err)?).map_err(|e|e.to_string())?;
        a.truncate(a.len()-2);
    }
    if !(a.len()==6||a.len()==8&&a[6]=="--settings") || a[4]!="--version" {
        return Err("packer TREE ORIGINALS OUT_DIR --version TEXT [--settings settings.json] [--pieces pieces.json] --existing EXISTING_TREE".into())
    }
    let mut settings=if a.len()==8 {
        serde_json::from_slice::<Settings>(&fs::read(&a[7]).map_err(err)?).map_err(|e|e.to_string())?
    } else {Settings::default_file()};
    settings.version=a[5].to_string_lossy().into();
    if !settings.validate(){return Err("Invalid settings.".into())}
    let tree=fs::canonicalize(&a[1]).map_err(err)?;
    let base=fs::canonicalize(&a[2]).map_err(err)?;
    let out=PathBuf::from(&a[3]);
    let mut ancestor=std::path::absolute(&out).map_err(err)?;
    while !ancestor.exists(){if !ancestor.pop(){return Err("Choose a local output folder.".into())}}
    let dest=key(&fs::canonicalize(ancestor).map_err(err)?.to_string_lossy());
    if [&tree,&existing,&base].iter().any(|p|Path::new(&dest).starts_with(key(&p.to_string_lossy()))) {
        return Err("Choose an output folder outside both inputs.".into())
    }
    fs::create_dir_all(&out).map_err(err)?;
    let tmp=out.join(format!("phoenix-{}.tmp",std::process::id()));
    let mut f=File::create_new(&tmp).map_err(err)?;
    let result=write(&mut f,&tree,&existing,&base,settings,&pieces);
    drop(f);
    let result=result.and_then(|_|fs::rename(&tmp,out.join("phoenix.pack")).map_err(err));
    if result.is_err(){let _=fs::remove_file(&tmp);}
    result
}
fn main(){
    let t=Instant::now();
    if let Err(e)=pack(){eprintln!("{e}");std::process::exit(1)}
    eprintln!("Packed in {:.2} s.",t.elapsed().as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_physical_pack_two_byte_exact_restores() {
        let dir=env::temp_dir().join(format!("phoenix-roundtrip-{}",std::process::id()));
        fs::create_dir(&dir).unwrap();
        let (base,all,rooms)=(dir.join("game"),dir.join("all"),dir.join("existing"));
        let settings=Settings::default_file();
        let put=|root:&Path,path:&str,data:&[u8]|{
            let name=root.join(path);
            fs::create_dir_all(name.parent().unwrap()).unwrap();
            fs::write(name,data).unwrap();
        };
        for path in ROOM_FILES {put(&all,path,b"full only")}
        for path in ["rac3-play.exe","data/phoenix/light.txt","mods/phoenix-remake/mod.json",settings.banner.as_str()] {
            for tree in [&all,&rooms]{put(tree,path,b"shared")}
        }
        for path in ["data/phoenix/remake.txt","data/phoenix/files.txt","data/maps/03/irradiance.bin",
            "data/phoenix/pages/03/pages/pages.pack","data/maps/03/room.rt",
            "data/packets/Surfaces/winner19/03/lights.bin","data/packets/Surfaces/winner19/03/clusters.bin"] {
            put(&base,path,&[47u8;512]);
            put(&all,path,&[55u8;512]);
            put(&rooms,path,&[62u8;512]);
        }
        let path=dir.join("phoenix.pack");
        write(&mut File::create_new(&path).unwrap(),&all,&rooms,&base,settings,&Pieces::new()).unwrap();
        for (choice,tree) in [(Rooms::All,&all),(Rooms::Existing,&rooms)] {
            let mut p=Pack::open(&path).unwrap();
            assert_eq!(p.manifest.entries.len(),21);
            assert_eq!(p.manifest.entries.iter().filter(|e|e.rooms.is_none()).count(),4);
            p.manifest.select(choice);
            assert_eq!(p.manifest.entries.len(),files(tree).unwrap().len());
            for e in &p.manifest.entries {
                let bytes=if e.kind=="delta"{fs::read(base.join(&e.path)).unwrap()}else{vec![]};
                let actual=restore(&mut p.file,e,bytes).unwrap();
                assert_eq!(actual,fs::read(tree.join(&e.path)).unwrap());
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
