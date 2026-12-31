// SPDX-License-Identifier: GPL-3.0-or-later
#![windows_subsystem="windows"]
#[path="setup/host.rs"] mod host;
#[path="setup/job.rs"] mod job;
#[path="setup/ui.rs"] mod ui;

use phoenix::*;
use std::{env,fs::{self,File},io::Write,path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::Instant};

#[derive(PartialEq,Eq,Clone,Copy,Default,Debug)]
enum Action {#[default] Install, Check, Update, Remove}
#[derive(Clone,Default)]
struct Options {
    rooms:Option<Rooms>,game:PathBuf,to:PathBuf,action:Action,delete_saves:bool,icon:bool,threads:usize,
    log:Option<PathBuf>,low_space:bool,no_links:bool,fail:String,cancel_at:String,
}
impl Options {
    fn parse(args:&[String])->R<Self>{
        let mut o=Self{icon:true,threads:6,..Default::default()};
        let mut i=args.iter();
        let bad="Use --quiet --game DIR --to DIR and choose one action.";
        while let Some(a)=i.next(){
            match a.as_str(){
                "--quiet"=>(),
                "--game"=>o.game=i.next().ok_or(bad)?.into(),
                "--to"=>o.to=i.next().ok_or(bad)?.into(),
                "--log"=>o.log=Some(i.next().ok_or(bad)?.into()),
                "--threads"=>o.threads=i.next().ok_or(bad)?.parse().map_err(|_|bad)?,
                "--rooms" if o.rooms.is_none()=>o.rooms=Some(match i.next().map(String::as_str) {
                    Some("all")=>Rooms::All, Some("existing")=>Rooms::Existing,
                    _=>return Err("Use --rooms all or --rooms existing.".into())
                }),
                "--no-icon"=>o.icon=false,
                "--delete-saves"=>o.delete_saves=true,
                "--check"|"--update"|"--remove" if o.action==Action::Install=>{
                    o.action=match a.as_str(){"--check"=>Action::Check,"--update"=>Action::Update,_=>Action::Remove}
                },
                "--simulate-no-space"|"--test-no-space"=>o.low_space=true,
                "--simulate-no-links"|"--test-no-links"=>o.no_links=true,
                "--fail-at"|"--test-fail"=>o.fail=i.next().ok_or(bad)?.clone(),
                "--cancel-at"=>o.cancel_at=i.next().ok_or(bad)?.clone(),
                _=>return Err(bad.into()),
            }
        }
        if o.to.as_os_str().is_empty()||o.game.as_os_str().is_empty()||!(1..=6).contains(&o.threads)
            ||o.delete_saves && o.action!=Action::Remove {return Err(bad.into())}
        for point in [&o.fail,&o.cancel_at]{
            if !matches!(point.as_str(),""|"links"|"copies"|"remake"|"verify"|"commit"|"originals"|"pack"){return Err(bad.into())}
        }
        Ok(o)
    }
}
#[derive(Clone,Default)]
struct Status {percent:u32,step:String,need:u64,free:u64,committing:bool}
struct Work {
    o:Options,status:Mutex<Status>,cancel:AtomicBool,start:Instant,publication:Mutex<()>,
}
impl Work {
    fn new(o:Options)->Arc<Self>{Arc::new(Self{o,status:Mutex::default(),cancel:AtomicBool::new(false),start:Instant::now(),publication:Mutex::new(())})}
    fn alive(&self)->R<()> {
        if self.cancel.load(Ordering::Relaxed){Err("Setup was cancelled.".into())}else{Ok(())}
    }
    fn step(&self,stage:&str,span:(u32,u32),k:usize,total:usize,label:&str)->R<()>{
        let p=span.0+(span.1-span.0)*k as u32/total.max(1) as u32;
        {
            let mut s=self.status.lock().unwrap();
            if p>=s.percent{s.percent=p;s.step=label.to_owned()}
        }
        if k*2>=total {
            if stage==self.o.cancel_at {self.cancel.store(true,Ordering::Relaxed)}
            if stage==self.o.fail {return Err(format!("A test fault stopped Setup during {stage}."))}
        }
        self.alive()
    }
    fn commit(&self)->R<()>{
        let _gate=self.publication.lock().unwrap();
        self.step("commit",(99,99),1,1,"Finishing up")?;
        let mut state=self.status.lock().unwrap();
        self.alive()?;
        state.committing=true;
        Ok(())
    }
    fn run(&self)->R<String>{
        set_threads(self.o.threads);
        let res=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||job::run(self)))
            .unwrap_or_else(|_|Err("Restart Setup with a fresh copy of phoenix.pack.".into()));
        res.map_err(|s|if s.contains("left at") {s}else{format!("{s} No changes were kept.")})
    }
}
fn pack_path()->PathBuf{env::current_exe().unwrap().with_file_name("phoenix.pack")}
fn message(o:&Options,s:&str){
    println!("{s}");
    if let Some(log)=&o.log {
        let write=||->R<()>{
            let a=std::path::absolute(log).map_err(|_|"Invalid log path.")?;
            let p=host::dir(a.parent().ok_or("No parent.")?)?;
            let name=a.file_name().and_then(|v|v.to_str()).filter(|v|safe_part(v)).ok_or("Invalid log name.")?;
            for path in [Some(o.game.clone()),Some(o.to.clone()),job::data_dir(&o.game).ok()] .into_iter().flatten(){
                let path=fs::canonicalize(&path).or_else(|_|std::path::absolute(&path)).map_err(|_|"Invalid path.")?;
                if host::inside(&p,&path){return Err("Keep the log outside both games.".into())}
            }
            let mut f=File::create_new(p.join(name)).map_err(|e|e.to_string())?;
            writeln!(f,"{s}").map_err(|e|e.to_string())
        };
        if let Err(e)=write(){eprintln!("Log: {e}")}
    }
}
fn main(){
    let args:Vec<_>=env::args().skip(1).collect();
    if args.first().is_some_and(|x|x=="--render-tests"){
        if let Err(e)=ui::render(){eprintln!("{e}");std::process::exit(1)}
        return
    }
    if !args.iter().any(|x|x=="--quiet"){
        match host::unique(){Ok(_lock)=>ui::run(),Err(e)=>ui::alert(&e)}
        return
    }
    let o=Options::parse(&args).unwrap_or_else(|e|{eprintln!("{e}");std::process::exit(2)});
    let _lock=host::unique().unwrap_or_else(|e|{message(&o,&e);std::process::exit(3)});
    let w=Work::new(o);
    let r=w.run();
    let code=if r.is_ok(){0}else if w.cancel.load(Ordering::Relaxed){5}else{4};
    let msg=r.unwrap_or_else(|e|e);
    let state=w.status.lock().unwrap();
    message(&w.o,&format!("{}\nNeeded {} bytes, free {} bytes.\nElapsed {:.2} s.",msg,state.need,state.free,w.start.elapsed().as_secs_f64()));
    std::process::exit(code)
}

#[cfg(test)]
mod choices {
    use super::*;
    fn parse(extra:&str)->R<Options>{
        Options::parse(&format!("--quiet --game game --to copy {extra}").split_whitespace().map(String::from).collect::<Vec<_>>())
    }
    #[test]
    fn room_arguments(){
        assert_eq!(parse("--update").unwrap().rooms,None);
        assert_eq!(parse("--rooms all").unwrap().rooms,Some(Rooms::All));
        assert_eq!(parse("--rooms existing --check").unwrap().rooms,Some(Rooms::Existing));
        for bad in ["--rooms","--rooms both","--rooms all --rooms existing"]{assert!(parse(bad).is_err())}
    }
}
