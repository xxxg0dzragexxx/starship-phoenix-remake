// SPDX-License-Identifier: GPL-3.0-or-later
//! Gate T9. No dependencies on the Phoenix library or packer's matching code.
//! Reads the manifest with serde_json and uses the independent rzopen decoder.
#[path="audit/rzopen.rs"] mod rz;
use std::{fs::{self,File},path::{Path,PathBuf},io::{Read,Write,Seek,SeekFrom,BufWriter},collections::{HashMap,BTreeMap},time::Instant};
use serde_json::Value;
use sha2::{Sha256,Digest};

fn read(game:&Path,name:&str)->Vec<u8>{
    if game.join(name).is_file(){fs::read(game.join(name)).unwrap()}
    else{rz::whole(&fs::read(game.join(format!("{name}.rz"))).unwrap(),6).unwrap()}
}
fn word(b:&[u8])->u64 {u64::from_le_bytes(b[..8].try_into().unwrap())}
#[inline(always)]
fn seed(b:&[u8])->u64{
    let a=word(b).wrapping_mul(0x9e3779b185ebca87)^word(&b[8..]).rotate_left(27);
    let c=word(&b[16..]).wrapping_mul(0xd6e8feb86659fd93)^word(&b[24..]).rotate_left(39);
    let x=a.wrapping_add(c.rotate_left(15)).wrapping_mul(0x94d049bb133111eb);
    let x=(x^(x>>33)).wrapping_mul(0xbf58476d1ce4e5b9);
    x^(x>>32)
}
fn sig(w:&[u8])->u64{seed(w)^seed(&w[32..]).rotate_left(21)}
fn trivial(w:&[u8])->bool{(1..=8).any(|i|w[..64-i]==w[i..])}
fn deltas(game:&Path,pack:&mut File,entries:&[Value],dir:&Path){
    let mut rows=File::create(dir.join("delta-scan.tsv")).unwrap();
    writeln!(rows,"file\tbase\tdecoded_windows\tpacked_windows\ttrivial_hits\tnontrivial_hits").unwrap();
    let mut bad=0;
    let mut totals=(0,0,0);
    for e in entries.iter().filter(|v|v["kind"]=="delta"){
        let name=e["path"].as_str().unwrap();
        let mut blob=vec![0;e["length"].as_u64().unwrap() as usize];
        pack.seek(SeekFrom::Start(e["offset"].as_u64().unwrap())).unwrap();
        pack.read_exact(&mut blob).unwrap();
        let decoded=rz::whole(&blob,6).unwrap();
        assert_eq!(decoded.len(),e["size"].as_u64().unwrap() as usize);
        for b in e["originals"].as_array().unwrap(){
            let n=b["path"].as_str().unwrap();
            let src=read(game,n);
            assert_eq!(format!("{:x}",Sha256::digest(&src)),b["sha256"]);
            let mut plain=0;let mut hits=0;
            if decoded.len().max(blob.len())>=64 && src.len()>=64{
                // Store actual positions. Resolving collisions compares all 64 bytes.
                let cap=(src.len()*2).next_power_of_two();
                let mut places=vec![u32::MAX;cap];
                for (i,w) in src.windows(64).enumerate(){
                    let mut k=sig(w) as usize&(cap-1);
                    while places[k]!=u32::MAX{
                        let j=places[k] as usize;
                        if &src[j..j+64]==w{break}
                        k=(k+1)&(cap-1);
                    }
                    places[k]=i as u32;
                }
                for (label,d) in [("decoded",&decoded),("packed",&blob)] {
                    for (at,w) in d.windows(64).enumerate(){
                        let mut k=sig(w) as usize&(cap-1);
                        while places[k]!=u32::MAX{
                            let j=places[k] as usize;
                            if &src[j..j+64]==w{
                                if trivial(w){plain+=1}else{
                                    if hits<5{eprintln!("MATCH {name} {label} {at} base {j}")}
                                    hits+=1;
                                }
                                break
                            }
                            k=(k+1)&(cap-1);
                        }
                    }
                }
            }
            writeln!(rows,"{name}\t{n}\t{}\t{}\t{plain}\t{hits}",decoded.len().saturating_sub(63),blob.len().saturating_sub(63)).unwrap();
            bad+=hits;
            totals.0+=decoded.len().saturating_sub(63);totals.1+=blob.len().saturating_sub(63);totals.2+=plain;
        }
    }
    println!("Delta windows decoded {} packed {} trivial {} other {bad}",totals.0,totals.1,totals.2);
    assert_eq!(bad,0);
}
use std::sync::atomic::{AtomicU64,Ordering::Relaxed};
struct Filter(Vec<AtomicU64>);
impl Filter{
    fn new(power:usize)->Self{Self((0..1usize<<(power-6)).map(|_|AtomicU64::new(0)).collect())}
    #[inline(always)]
    fn bit(&self,k:u64)->(&AtomicU64,u64){
        (&self.0[(k as usize>>6)&(self.0.len()-1)],1u64<<(k&63))
    }
    #[inline(always)]
    fn has(&self,x:u64)->bool{
        [x,x.rotate_left(32),x.wrapping_mul(0xa0761d6478bd642f)>>20,x.wrapping_mul(0xe7037ed1a0b428db)>>27].into_iter().all(|k|{
            let (p,b)=self.bit(k);p.load(Relaxed)&b!=0
        })
    }
    fn add(&self,x:u64){
        for k in [x,x.rotate_left(32),x.wrapping_mul(0xa0761d6478bd642f)>>20,x.wrapping_mul(0xe7037ed1a0b428db)>>27]{
            let (p,b)=self.bit(k);p.fetch_or(b,Relaxed);
        }
    }
}
fn originals(dir:&Path,game:&Path,v:&mut Vec<(String,Vec<u8>)>){
    for e in fs::read_dir(dir).unwrap(){
        let p=e.unwrap().path();
        if p.is_dir(){originals(&p,game,v);continue}
        let n=p.strip_prefix(game).unwrap().to_str().unwrap().replace('\\',"/");
        let d=fs::read(p).unwrap();
        v.push((n.clone(),if n.ends_with(".rz"){rz::whole(&d,6).unwrap()}else{d}));
    }
}
// Every 64-byte query contains a full 32-byte seed starting at ceil(i/32)*32.
// Probe that seed at EVERY position of every reference. The two bit filters
// can introduce extra candidates, never false negatives. Final keys are exact.
fn candidates(x:&[u8],seeds:&Filter,mut f:impl FnMut(usize,&[u8;64])){
    for at in (0..x.len().saturating_sub(31)).step_by(32){
        if seeds.has(seed(&x[at..])) {
            let from=at.saturating_sub(31);
            for i in from..(at+1).min(x.len().saturating_sub(63)){f(i,x[i..i+64].try_into().unwrap())}
        }
    }
}
// Compact, lossless hit listing. For each equal key report ALL occurrences in
// each file as arithmetic progressions of start offsets, including overlaps.
#[derive(Default)]
struct Positions(BTreeMap<u32,Vec<(usize,usize,usize)>>);
impl Positions{
    fn add(&mut self,id:u32,i:usize){
        let list=self.0.entry(id).or_default();
        if let Some((a,b,s))=list.last_mut(){
            if a==b{*s=i-*b;*b=i;return}
            if i-*b==*s{*b=i;return}
        }
        list.push((i,i,0));
    }
    fn write(&self,out:&mut impl Write,what:&str,path:&str)->usize{
        let mut count=0;
        for (id,spans) in &self.0{for (a,b,s) in spans{
            count+=(b-a)/(*s).max(1)+1;
            writeln!(out,"{id}\t{what}\t{path}\t{a}\t{b}\t{s}").unwrap()
        }}
        count
    }
}
fn whole(game:&Path,tree:&Path,entries:&[Value],dir:&Path){
    let start=Instant::now();
    let names:Vec<_>=entries.iter().filter(|e|e["kind"]=="whole").map(|e|e["path"].as_str().unwrap()).collect();
    let mut bases=vec![];
    for part in ["data/maps/03","data/packets/Surfaces/winner19/03","data/sheet_tables/03"]{
        originals(&game.join(part),game,&mut bases);
    }
    bases.sort_by(|a,b|a.0.cmp(&b.0));
    let mut listing=File::create(dir.join("whole-references.tsv")).unwrap();
    for (n,x) in &bases {writeln!(listing,"{n}\t{}",x.len()).unwrap()}
    println!("Read {} originals, {} bytes unpacked in {:.1}s",bases.len(),bases.iter().map(|(_,x)|x.len()).sum::<usize>(),start.elapsed().as_secs_f64());
    let seeds=Filter::new(30);
    for &n in &names{
        let x=fs::read(tree.join(n)).unwrap();
        for b in x.chunks_exact(32){seeds.add(seed(b))}
    }
    let common=Filter::new(28);
    for (_,d) in &bases{
        let n=d.len().saturating_sub(31);
        std::thread::scope(|s|{
            for part in 0..6 {
                let lo=part*n/6;let hi=(part+1)*n/6;
                let (common,seeds)=(&common,&seeds);
                if lo==hi{continue}
                s.spawn(move||{
                    let mut last=None;
                    for b in d[lo..hi+31].windows(32){
                        let k=seed(b);
                        if last==Some(k){continue}
                        last=Some(k);
                        if seeds.has(k){common.add(k)}
                    }
                });
            }
        });
    }
    drop(seeds);
    println!("Compared all seed offsets in {:.1}s",start.elapsed().as_secs_f64());
    // An aligned 32-byte seed can be common padding between otherwise
    // unrelated records. Filter full windows in both directions before
    // materializing any exact keys, so that padding does not blow up memory.
    let proposed=Filter::new(31);
    let mut possible=0u64;
    for &n in &names {
        let x=fs::read(tree.join(n)).unwrap();
        let prev=possible;
        candidates(&x,&common,|_,b|{proposed.add(sig(b));possible+=1;});
        if possible-prev>100000{println!("{n} {} seed candidates",possible-prev);}
    }
    println!("{} possible windows at {:.1}s",possible,start.elapsed().as_secs_f64());
    let confirmed=Filter::new(30);
    for (_,d) in &bases{
        let n=d.len().saturating_sub(63);
        std::thread::scope(|s|{
            for part in 0..6 {
                let lo=part*n/6;let hi=(part+1)*n/6;
                let (confirmed,proposed)=(&confirmed,&proposed);
                if lo==hi{continue}
                s.spawn(move||{
                    let mut last=None;
                    for b in d[lo..hi+63].windows(64){
                        let k=sig(b);
                        if last==Some(k){continue}
                        last=Some(k);
                        if proposed.has(k){confirmed.add(k)}
                    }
                });
            }
        });
    }
    drop(proposed);
    let mut keys=HashMap::<[u8;64],u32>::new();
    let filter=Filter::new(25);
    for &name in &names{
        let x=fs::read(tree.join(name)).unwrap();
        candidates(&x,&common,|_,b|{
            if !confirmed.has(sig(b)){return}
            if keys.insert(*b,0).is_none(){filter.add(sig(b))}
            assert!(keys.len()<5_000_000,"Too many distinct matches for this batch, {name}.");
        })
    }
    drop(confirmed);
    println!("{} windows with {} distinct candidate keys in {:.1}s",possible,keys.len(),start.elapsed().as_secs_f64());
    let mut out=BufWriter::new(File::create(dir.join("whole-hits.tsv")).unwrap());
    writeln!(out,"id\tside\tfile\tfirst_start\tlast_start\tstep").unwrap();
    let mut id=0u32;
    let mut simple=0;
    for (n,x) in &bases{
        let mut positions=Positions::default();
        for (i,b) in x.windows(64).enumerate(){
            if filter.has(sig(b)){
                if let Some(k)=keys.get_mut(b){
                    if *k==0{id+=1;*k=id;simple+=trivial(b) as usize;}
                    positions.add(*k,i);
                }
            }
        }
        positions.write(&mut out,"original",n);
    }
    drop(filter);
    let mut summary=File::create(dir.join("whole-summary.tsv")).unwrap();
    writeln!(summary,"file\ttrivial_starts\tother_starts").unwrap();
    let (mut files,mut total,mut other)=(0,0,0);
    for &n in &names{
        let x=fs::read(tree.join(n)).unwrap();
        let mut positions=Positions::default();
        let mut easy=0;
        candidates(&x,&common,|i,b|{
            let k=*keys.get(b).unwrap_or(&0);
            if k!=0{positions.add(k,i);easy+=trivial(b) as usize;}
        });
        let count=positions.write(&mut out,"whole",n);
        if count>0{writeln!(summary,"{n}\t{easy}\t{}",count-easy).unwrap();files+=1;}
        total+=count;
        other+=count-easy;
    }
    println!("Checked {} whole, {files} files with {total} matching windows ({other} nontrivial), {id} distinct ({simple} trivial) in {:.1}s",names.len(),start.elapsed().as_secs_f64());
}
fn main(){
    let a:Vec<_>=std::env::args().skip(1).collect();
    if a[0]=="--dummy"{std::thread::sleep(std::time::Duration::from_secs(40));return}
    if a[0]=="--plain"{
        let mut f=File::create_new(&a[2]).unwrap();
        f.write_all(&rz::whole(&fs::read(&a[1]).unwrap(),6).unwrap()).unwrap();return
    }
    let game=PathBuf::from(&a[0]);let tree=PathBuf::from(&a[1]);let dir=PathBuf::from(&a[3]);
    let mut pack=File::open(&a[2]).unwrap();
    let mut h=[0;16];pack.read_exact(&mut h).unwrap();
    pack.seek(SeekFrom::Start(word(&h[8..]))).unwrap();
    let mut json=vec![];pack.read_to_end(&mut json).unwrap();
    let manifest:Value=serde_json::from_slice(&json[..json.len()-32]).unwrap();
    assert_eq!(&h[..8],b"PHXPK002");
    let which=a.get(4).expect("audit GAME TREE PACK DIR all|existing");
    assert!(matches!(which.as_str(),"all"|"existing"));
    let chosen:Vec<_>=manifest["entries"].as_array().unwrap().iter()
        .filter(|e|e["rooms"].is_null()||e["rooms"].as_str()==Some(which.as_str())).cloned().collect();
    let entries=chosen.as_slice();
    deltas(&game,&mut pack,entries,&dir);
    whole(&game,&tree,entries,&dir);
}

