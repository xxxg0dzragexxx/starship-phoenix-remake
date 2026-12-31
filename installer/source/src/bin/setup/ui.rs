// SPDX-License-Identifier: GPL-3.0-or-later
//! Single custom-painted Win32 window. The release gate uses the same DIB,
//! layout and GDI calls as WM_PAINT, without needing a visible desktop.
use super::*;
use super::host::{display,wide};
use std::{cell::RefCell,io::Cursor,ptr::{null,null_mut},thread::JoinHandle};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,
    UI::{WindowsAndMessaging::*,HiDpi::*,Input::KeyboardAndMouse::*}};
use windows::{core::PCWSTR,Win32::{System::Com::*,UI::Shell::*}};

const WIDTH:i32=692;
const HEIGHT:i32=580;
const STYLE:u32=WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX;
const WHITE:u32=0xf1f5f7;
const SOFT:u32=0xabb9c5;
const MINT:u32=0x7de2d0;
const DIM:u32=0x82919e;
const BG:u32=0x13191f;
const FIELD:u32=0x1b232b;
const EDGE:u32=0x34414c;
const PINK:u32=0xffac9e;
type Bounds=(i32,i32,i32,i32);
fn color(c:u32)->u32{((c&255)<<16)|(c&0xff00)|(c>>16)}
fn px(dpi:u32,n:i32)->i32{(n*dpi as i32+48)/96}

#[derive(Clone,Copy,PartialEq,Eq)]
enum State{Start,Checking,Working,Finished,Fault,Existing}
#[derive(Clone,Copy,PartialEq,Eq,Default)]
enum Cmd {#[default] None,Game,To,Bay,Icon,Saves,Install,Retry,Cancel,Play,Remove,Update,Close}
impl Cmd{
    fn rect(self)->Bounds{
        match self{
            Self::Game=>(32,180,628,44),Self::To=>(32,262,628,44),
            Self::Bay=>(32,340,628,30),
            Self::Icon=>(32,370,295,30),Self::Saves=>(337,370,323,30),
            Self::Remove=>(32,514,115,42),Self::Update=>(402,514,120,42),
            Self::Close=>(402,514,120,42),Self::None=>(0,0,0,0),_=>(534,514,126,42)
        }
    }
    fn name(self)->&'static str{
        match self{
            Self::Install=>"install",Self::Play=>"play",Self::Update=>"update",Self::Retry=>"retry",
            Self::Cancel=>"cancel",Self::Close=>"close",Self::Remove=>"remove",Self::Icon=>"shortcut",
            Self::Bay=>"bay",Self::Saves=>"saves",_=>"change"
        }
    }
}
struct Picture{w:usize,h:usize,rgba:Vec<u8>}
fn banner(pack:&mut Pack)->Option<Picture>{
    let path=&pack.manifest.settings.banner;
    let e=pack.manifest.entries.iter().find(|e|&e.path==path)?;
    let data=restore(&mut pack.file,e,vec![]).ok()?;
    let mut d=png::Decoder::new(Cursor::new(data));
    d.set_transformations(png::Transformations::EXPAND|png::Transformations::STRIP_16);
    let mut r=d.read_info().ok()?;
    let mut buf=vec![0;r.output_buffer_size()?.min(64<<20)];
    let meta=r.next_frame(&mut buf).ok()?;
    let mut rgba=Vec::new();
    for p in buf[..meta.buffer_size()].chunks_exact(meta.color_type.samples()){
        rgba.extend(match meta.color_type{
            png::ColorType::Rgb=>[p[0],p[1],p[2],255],
            png::ColorType::Rgba=>[p[0],p[1],p[2],p[3]],
            png::ColorType::Grayscale=>[p[0],p[0],p[0],255],
            png::ColorType::GrayscaleAlpha=>[p[0],p[0],p[0],p[1]],
            _=>return None,
        })
    }
    Some(Picture{w:meta.width as usize,h:meta.height as usize,rgba})
}
struct Scene{
    settings:Settings,banner:Option<Picture>,game:PathBuf,to:PathBuf,bay:bool,applied_bay:bool,icon:bool,saves:bool,
    state:State,info:Status,eta:String,hover:Cmd,focus:Cmd,pressed:Cmd,existing:bool,
}
impl Scene{
    fn new(mut settings:Settings,banner:Option<Picture>)->Self{
        for (k,v) in Settings::default_file().texts{settings.texts.entry(k).or_insert(v);}
        Self{settings,banner,game:PathBuf::new(),to:PathBuf::new(),bay:true,applied_bay:true,icon:true,saves:false,
            state:State::Start,info:Status::default(),eta:String::new(),hover:Cmd::None,focus:Cmd::None,
            pressed:Cmd::None,existing:false}
    }
    fn text<'a>(&'a self,k:&'a str)->&'a str{self.settings.texts.get(k).map(String::as_str).unwrap_or(k)}
    fn busy(&self)->bool{matches!(self.state,State::Checking|State::Working)}
    fn controls(&self)->Vec<Cmd>{
        if self.busy(){return if self.info.committing{vec![]}else{vec![Cmd::Cancel]}}
        let mut v=vec![Cmd::Game,Cmd::To];
        if self.state!=State::Finished{v.extend([Cmd::Bay,Cmd::Icon])}
        if self.existing&&self.state!=State::Finished{
            v.extend([Cmd::Saves,Cmd::Remove,Cmd::Update]); if self.bay==self.applied_bay{v.push(Cmd::Play)}
        }else{
            v.push(Cmd::Close);
            v.push(match self.state{State::Finished=>Cmd::Play,State::Fault=>Cmd::Retry,_=>Cmd::Install});
        }
        v
    }
    fn hit(&self,dpi:u32,l:LPARAM)->Cmd{
        let (x,y)=(l as i16 as i32,(l>>16) as i16 as i32);
        self.controls().into_iter().find(|c|{
            let (a,b,w,h)=c.rect();
            (px(dpi,a)..px(dpi,a+w)).contains(&x)&&(px(dpi,b)..px(dpi,b+h)).contains(&y)
        }).unwrap_or_default()
    }
}
struct Canvas{dc:HDC,bmp:HBITMAP,old:HGDIOBJ,buf:*mut u8,w:i32,h:i32,dpi:u32}
impl Drop for Canvas{fn drop(&mut self){unsafe{
    SelectObject(self.dc,self.old);DeleteObject(self.bmp);DeleteDC(self.dc);
}}}
impl Canvas{
    unsafe fn new(dpi:u32)->Option<Self>{
        let (w,h)=(px(dpi,WIDTH),px(dpi,HEIGHT));
        let dc=CreateCompatibleDC(null_mut());
        if dc.is_null(){return None}
        let mut bi=BITMAPINFO::default();
        bi.bmiHeader=BITMAPINFOHEADER{biSize:std::mem::size_of::<BITMAPINFOHEADER>() as u32,biWidth:w,
            biHeight:-h,biPlanes:1,biBitCount:32,biCompression:BI_RGB,..Default::default()};
        let mut data=null_mut();
        let bmp=CreateDIBSection(dc,&bi,DIB_RGB_COLORS,&mut data,null_mut(),0);
        if bmp.is_null(){DeleteDC(dc);return None}
        let old=SelectObject(dc,bmp);
        SetBkMode(dc,TRANSPARENT as i32);
        Some(Self{dc,bmp,old,buf:data.cast(),w,h,dpi})
    }
    fn px(&self,n:i32)->i32{px(self.dpi,n)}
    fn rect(&self,(x,y,w,h):Bounds)->RECT{
        RECT{left:self.px(x),top:self.px(y),right:self.px(x+w),bottom:self.px(y+h)}
    }
    unsafe fn box_at(&self,b:Bounds,fill:u32,border:u32,r:i32){
        let rc=self.rect(b);
        let brush=CreateSolidBrush(color(fill));
        if r==0{FillRect(self.dc,&rc,brush);}
        else{
            let pen=CreatePen(PS_SOLID,self.px(1),color(border));
            let op=SelectObject(self.dc,pen);
            let ob=SelectObject(self.dc,brush);
            let radius=self.px(2*r);
            RoundRect(self.dc,rc.left,rc.top,rc.right,rc.bottom,radius,radius);
            SelectObject(self.dc,op);SelectObject(self.dc,ob);DeleteObject(pen);
        }
        DeleteObject(brush);
    }
    unsafe fn line(&self,points:&[(i32,i32)],ink:u32,width:i32){
        let pen=CreatePen(PS_SOLID,self.px(width),color(ink));
        let op=SelectObject(self.dc,pen);
        for (n,&(x,y)) in points.iter().enumerate(){
            if n==0{MoveToEx(self.dc,self.px(x),self.px(y),null_mut());}
            else{LineTo(self.dc,self.px(x),self.px(y));}
        }
        SelectObject(self.dc,op);DeleteObject(pen);
    }
    unsafe fn text(&self,b:Bounds,txt:&str,size:i32,weight:i32,ink:u32,style:u32){
        let face=wide("Segoe UI");
        let f=CreateFontW(-self.px(size),0,0,0,weight,0,0,0,DEFAULT_CHARSET as u32,0,0,ANTIALIASED_QUALITY as u32,0,face.as_ptr());
        let old=SelectObject(self.dc,f);
        SetTextColor(self.dc,color(ink));
        let s=wide(txt);
        let mut rc=self.rect(b);
        let mode=if style&DT_WORDBREAK!=0{0}else{DT_SINGLELINE|DT_VCENTER};
        let ellipsis=if style&DT_PATH_ELLIPSIS!=0{0}else{DT_END_ELLIPSIS};
        DrawTextW(self.dc,s.as_ptr(),-1,&mut rc,style|mode|ellipsis|DT_NOPREFIX);
        SelectObject(self.dc,old);DeleteObject(f);
    }
    unsafe fn header(&self,picture:Option<&Picture>){
        let (w,h)=(self.w as usize,self.px(140) as usize);
        let pixels=std::slice::from_raw_parts_mut(self.buf,w*h*4);
        for y in 0..h{
            for x in 0..w{
                let a=x as f32/w as f32;
                let b=y as f32/h as f32;
                let p=&mut pixels[(y*w+x)*4..][..4];
                let u=(0.85*a+0.15*(1.0-b)).clamp(0.,1.);
                let warm=((u-0.56)/0.44).clamp(0.,1.);
                let bg=[17.+24.*u+78.*warm,34.+48.*u-5.*warm,48.+53.*u-37.*warm];
                let (rgb,mix)=if let Some(pic)=picture{
                    let factor=(pic.w as f32/w as f32).min(pic.h as f32/h as f32);
                    let sx=((x as f32-w as f32*0.5)*factor+pic.w as f32*0.5) as usize;
                    let sy=((y as f32-h as f32*0.5)*factor+pic.h as f32*0.5) as usize;
                    let n=(sy.min(pic.h-1)*pic.w+sx.min(pic.w-1))*4;
                    let s=&pic.rgba[n..];
                    ([s[0] as f32,s[1] as f32,s[2] as f32],(s[3] as f32/255.)*(0.13+0.87*a.powi(2)))
                }else{(bg,0.)};
                for i in 0..3{p[2-i]=(bg[i]*(1.-mix)+rgb[i]*mix) as u8}
            }
        }
    }
    unsafe fn paint(&self,s:&Scene){
        self.header(s.banner.as_ref());
        self.box_at((0,140,WIDTH,HEIGHT-140),BG,0,0);
        self.text((32,16,628,23),&format!("RAC-RS 3     /     VERSION {}",s.settings.version),13,600,MINT,0);
        self.text((30,39,632,50),&s.settings.name,36,650,WHITE,0);
        self.text((32,91,628,31),s.text(if s.state==State::Finished{"done"}else if s.existing{"existing"}else{"start"}),16,400,0xe0eaf0,0);
        for (title,p,cmd) in [("game",&s.game,Cmd::Game),(if s.existing||s.state==State::Finished{"copy_ready"}else{"copy"},&s.to,Cmd::To)]{
            let (x,y,w,h)=cmd.rect();
            self.text((x,y-26,w,22),s.text(title),15,600,WHITE,0);
            let over=s.hover==cmd||s.focus==cmd;
            self.box_at(cmd.rect(),FIELD,if over{MINT}else{EDGE},7);
            self.line(&[(x+16,y+29),(x+16,y+15),(x+23,y+15),(x+26,y+18),(x+34,y+18),(x+34,y+29),(x+16,y+29)],SOFT,1);
            self.line(&[(x+16,y+20),(x+34,y+20)],SOFT,1);
            let path=if p.as_os_str().is_empty(){s.text("choose").to_string()}else{display(p)};
            self.text((x+47,y,w-170,h),&path,15,400,if p.as_os_str().is_empty(){DIM}else{WHITE},DT_PATH_ELLIPSIS);
            self.box_at((x+w-108,y+10,1,24),EDGE,0,0);
            self.text((x+w-108,y,108,h),s.text("change"),15,600,if s.busy(){DIM}else if over{WHITE}else{MINT},DT_CENTER);
        }
        let capacity=if s.info.need>0{
            format!("{} {:.1} GB {}      ·      {:.1} GB {}",s.text("about"),s.info.need as f64/1e9,s.text("needed"),s.info.free as f64/1e9,s.text("free"))
        }else if s.game.as_os_str().is_empty(){String::new()}else if s.state==State::Fault{s.text("no_space_info").to_owned()}else{s.text("counting").to_string()};
        self.text((32,315,628,26),&capacity,14,400,SOFT,0);
        if s.state==State::Finished{
            self.text((32,353,628,32),s.text(if s.icon{"icon_done"}else{"no_icon"}),15,400,MINT,0);
        }
        for (c,on) in [(Cmd::Bay,s.bay),(Cmd::Icon,s.icon),(Cmd::Saves,s.saves)]{
            if (c==Cmd::Saves&&!s.existing)||s.state==State::Finished{continue}
            let (x,y,w,h)=c.rect();
            let active=s.hover==c||s.focus==c;
            let tint=if s.busy(){DIM}else if active{WHITE}else{MINT};
            self.box_at((x+1,y+7,18,18),if on{tint}else{FIELD},if on||active{tint}else{DIM},4);
            if on{self.line(&[(x+5,y+16),(x+9,y+20),(x+15,y+12)],BG,2)}
            self.text((x+29,y,w-29,h),s.text(c.name()),15,400,if s.busy(){DIM}else{WHITE},0);
        }
        self.box_at((32,401,628,1),EDGE,0,0);
        let (headline,accent)=match s.state{
            State::Fault=>("fault",PINK),State::Start=>("ready",WHITE),State::Finished=>("finished",MINT),
            State::Existing=>("installed",MINT),State::Checking=>("checking",WHITE),State::Working=>("working",WHITE),
        };
        self.text((32,414,423,30),s.text(headline),18,600,accent,0);
        if s.busy(){
            let right=if s.eta.is_empty(){format!("{}%",s.info.percent)}else{format!("{}     ·     {}%",s.eta,s.info.percent)};
            self.text((411,414,249,30),&right,14,400,SOFT,DT_RIGHT);
        }
        let full=matches!(s.state,State::Finished|State::Existing);
        let pct=if full{100}else{s.info.percent.min(100)};
        self.box_at((32,452,628,6),EDGE,EDGE,3);
        if pct>0{self.box_at((32,452,(628*pct as i32/100).max(6),6),if s.state==State::Fault{PINK}else{MINT},if s.state==State::Fault{PINK}else{MINT},3)}
        self.text((32,466,628,43),&s.info.step,14,400,if s.state==State::Fault{WHITE}else{SOFT},DT_WORDBREAK);
        for c in s.controls(){
            if matches!(c,Cmd::Game|Cmd::To|Cmd::Saves|Cmd::Icon|Cmd::Bay){continue}
            let b=c.rect();
            let active=s.hover==c||s.focus==c;
            let primary=matches!(c,Cmd::Install|Cmd::Play|Cmd::Retry)||c==Cmd::Update&&s.bay!=s.applied_bay;
            let fill=if primary{if s.pressed==c{0x5ebfaf}else if active{0xaff4e6}else{MINT}}
                else if active{0x2b3944}else if c==Cmd::Remove{BG}else{FIELD};
            let edge=if s.focus==c{WHITE}else if primary||c==Cmd::Remove{fill}else{EDGE};
            self.box_at(b,fill,edge,7);
            self.text(b,s.text(c.name()),16,600,if primary{0x102824}else if c==Cmd::Remove{PINK}else{WHITE},DT_CENTER);
        }
    }
    unsafe fn png(&self,path:&Path)->R<()>{
        GdiFlush();
        let mut rgb=Vec::with_capacity((self.w*self.h*3) as usize);
        for p in std::slice::from_raw_parts(self.buf,(self.w*self.h*4) as usize).chunks_exact(4){
            rgb.extend([p[2],p[1],p[0]]);
        }
        let tmp=path.with_extension(format!("{}-tmp",std::process::id()));
        {
            let f=File::create_new(&tmp).map_err(|e|e.to_string())?;
            let mut enc=png::Encoder::new(f,self.w as u32,self.h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().map_err(|e|e.to_string())?.write_image_data(&rgb).map_err(|e|e.to_string())?;
        }
        fs::rename(&tmp,path).map_err(|e|e.to_string())
    }
}

fn load()->R<Scene>{
    let mut p=Pack::open(&pack_path())?;
    let image=banner(&mut p);
    Ok(Scene::new(p.manifest.settings,image))
}
pub fn render()->R<()>{
    let mut s=load()?;
    let path=std::env::current_dir().map_err(|e|e.to_string())?;
    if !path.join("gates.py").is_file()||path.join("rac3-play.exe").exists(){
        return Err("Run the window test inside the test directory.".into())
    }
    let drive=display(&path).chars().next().unwrap_or('D');
    s.game=PathBuf::from(format!(r"{drive}:\Games\RAC-RS 3"));
    s.to=s.game.with_file_name(&s.settings.folder);
    s.info.need=12_980_428_511;s.info.free=158_688_900_100;
    for (state,name,pct,detail) in [
        (State::Start,"start",0,s.text("ready_hint").to_owned()),
        (State::Checking,"checking",8,"Checking the original game files".into()),
        (State::Working,"working",62,"Building the new files".into()),
        (State::Finished,"finished",100,s.text("complete_hint").to_owned()),
        (State::Fault,"fault",10,"Repair data/packets/Surfaces/winner19/03/clusters.bin in the RAC-RS Launcher and try again. No changes were kept.".into()),
        (State::Existing,"existing",100,s.text("existing_hint").to_owned())]{
        s.state=state;s.info.percent=pct;s.info.step=detail;s.existing=state==State::Existing;s.bay=!s.existing;s.applied_bay=s.bay;
        s.eta=if state==State::Working{"About 40 s left".into()}else{String::new()};
        for scale in [100,150,200]{
            let c=unsafe{draw(&s,96*scale/100)}.ok_or("No drawing surface.")?;
            unsafe{c.png(&path.join(format!("window_{name}_{scale}.png")))?;}
        }
    }
    Ok(())
}
pub fn alert(text:&str){unsafe{MessageBoxW(null_mut(),wide(text).as_ptr(),wide("Setup").as_ptr(),MB_OK|MB_ICONWARNING);}}


// Downsample a 2x surface to keep text edges smooth even when the system
// disables font smoothing in an unattended session.
unsafe fn draw(scene:&Scene,dpi:u32)->Option<Canvas>{
    let canvas=Canvas::new(dpi)?;
    if dpi>240{canvas.paint(scene);return Some(canvas)}
    let big=Canvas::new(dpi*2)?;
    big.paint(scene);
    GdiFlush();
    let src=std::slice::from_raw_parts(big.buf,(big.w*big.h*4) as usize);
    let dst=std::slice::from_raw_parts_mut(canvas.buf,(canvas.w*canvas.h*4) as usize);
    let pitch=4*big.w as usize;
    for (y,line) in dst.chunks_mut(canvas.w as usize*4).enumerate(){
        let y=(2*y).min(big.h as usize-2);
        for (x,rgb) in line.chunks_exact_mut(4).enumerate(){
            let i=y*pitch+(2*x).min(big.w as usize-2)*4;
            for j in 0..3{
                rgb[j]=((src[i+j] as u16+src[i+j+4] as u16+src[i+pitch+j] as u16+src[i+pitch+j+4] as u16+2)/4) as u8
            }
        }
    }
    Some(canvas)
}
fn games()->Vec<PathBuf>{
    let mut list=vec![];
    if let Some(v)=env::var_os("APPDATA").map(PathBuf::from)
        .and_then(|p|fs::read(p.join("RAC-RS Launcher/library.json")).ok())
        .and_then(|d|serde_json::from_slice::<serde_json::Value>(&d).ok()){
        if let Some(a)=v["installs"].as_array(){
            for x in a{
                if x["game"]!="rac3"&&x["id"]!="rac3"{continue}
                if let Some(dir)=x["folder"].as_str().and_then(|p|host::dir(Path::new(p)).ok()){
                    if dir.join("rac3-play.exe").is_file()&&!list.contains(&dir){list.push(dir)}
                }
            }
        }
    }
    if list.is_empty(){
        if let Ok(path)=env::current_exe(){
            if let Some(p)=path.parent(){
                if p.join("rac3-play.exe").is_file(){list.push(host::clean(p))}
            }
        }
    }
    list
}
unsafe fn select_folder(hwnd:HWND,title:&str,start:&Path)->Option<PathBuf>{
    let dialog:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER).ok()?;
    dialog.SetOptions(FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_DONTADDTORECENT|FOS_NOCHANGEDIR).ok()?;
    dialog.SetTitle(PCWSTR(wide(title).as_ptr())).ok()?;
    if let Some(root)=start.ancestors().find(|p|!p.as_os_str().is_empty()&&p.is_dir()){
        let item:windows::core::Result<IShellItem>=SHCreateItemFromParsingName(PCWSTR(wide(root).as_ptr()),None);
        if let Ok(p)=item{let _=dialog.SetFolder(&p);}
    }
    dialog.Show(Some(windows::Win32::Foundation::HWND(hwnd))).ok()?;
    let path=dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let value=path.to_string().ok().map(PathBuf::from);
    CoTaskMemFree(Some(path.0.cast()));
    value
}
unsafe fn pick_game(hwnd:HWND,app:&App)->Option<PathBuf>{
    if app.games.len()>1{
        let menu=CreatePopupMenu();
        for (i,path) in app.games.iter().enumerate(){
            let flag=if path==&app.scene.game{MF_CHECKED}else{MF_STRING};
            AppendMenuW(menu,flag,i+1,wide(display(path).replace('&',"&&")).as_ptr());
        }
        AppendMenuW(menu,MF_SEPARATOR,0,null());
        AppendMenuW(menu,MF_STRING,app.games.len()+1,wide(app.scene.text("browse")).as_ptr());
        let mut pt=POINT{x:px(app.dpi,32),y:px(app.dpi,224)};
        ClientToScreen(hwnd,&mut pt);
        let choice=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY,pt.x,pt.y,0,hwnd,null()) as usize;
        DestroyMenu(menu);
        if choice==0{return None}
        if choice<=app.games.len(){return Some(app.games[choice-1].clone())}
    }
    select_folder(hwnd,app.scene.text("select_game"),&app.scene.game)
}
struct Running{w:Arc<Work>,task:JoinHandle<R<String>>,preview:bool}
struct App{
    scene:Scene,games:Vec<PathBuf>,dpi:u32,run:Option<Running>,pending:Option<Action>,
    close_after:bool,paused:bool,refresh:bool,
}
impl App{
    fn new(mut scene:Scene)->Self{
        let games=games();
        if let Some(g)=games.first(){
            scene.game=g.clone();scene.to=job::default_to(g,&scene.settings);
        }
        scene.bay=job::remembered(&scene.to)==Rooms::All;scene.applied_bay=scene.bay;
        let mut app=Self{scene,games,dpi:96,run:None,pending:None,close_after:false,paused:false,refresh:false};
        app.recheck();
        app
    }
    fn recheck(&mut self){
        self.pending=None;
        let s=&mut self.scene;
        s.focus=Cmd::None;s.hover=Cmd::None;s.pressed=Cmd::None;s.eta.clear();
        s.info=Status::default();
        s.existing=job::existing(&s.to);
        s.state=if s.existing{State::Existing}else{State::Start};
        s.info.step=s.text(if s.game.as_os_str().is_empty(){"pick_first"}else if s.existing&&s.bay!=s.applied_bay{"rooms_hint"}else if s.existing{"existing_hint"}else{"ready_hint"}).to_owned();
        if s.game.as_os_str().is_empty(){return}
        if let Some(run)=&self.run{
            run.w.cancel.store(true,Ordering::Relaxed);
            self.refresh=true;
        }else{self.start(Action::Check)}
    }
    fn start(&mut self,action:Action){
        let preview=action==Action::Check;
        if !preview{
            // Nothing can be changed from here on, also while a preview still ends: what was confirmed is what happens.
            let s=&mut self.scene;
            s.state=State::Checking;s.eta.clear();s.info.percent=0;
            s.info.step=s.text("checking").to_owned();s.focus=Cmd::None;s.hover=Cmd::None;s.pressed=Cmd::None;
        }
        if let Some(old)=&self.run{
            if old.preview{
                self.pending=Some(action);
                old.w.cancel.store(true,Ordering::Relaxed);
            }
            return
        }
        let s=&mut self.scene;
        let w=Work::new(Options{game:s.game.clone(),to:s.to.clone(),action,delete_saves:s.saves,
            rooms:Some(if s.bay{Rooms::All}else{Rooms::Existing}),icon:!preview&&s.icon,threads:5,..Default::default()});
        let work=w.clone();
        let task=std::thread::spawn(move||{
            if preview{job::estimate(&work).map(|_|String::new())}else{work.run()}
        });
        self.run=Some(Running{w,task,preview});
    }
    unsafe fn tick(&mut self,h:HWND){
        let Some(current)=&self.run else{return};
        if self.paused{return}
        if !current.task.is_finished(){
            if current.preview{return}
            let s=&mut self.scene;
            let mut state=current.w.status.lock().unwrap().clone();
            if state.need==0{state.need=s.info.need;state.free=s.info.free;}
            let p=state.percent;
            let elapsed=current.w.start.elapsed().as_secs_f64();
            let mut eta=String::new();
            if current.w.cancel.load(Ordering::Relaxed){
                state.step=s.text("cleaning").to_owned();state.committing=true;
            }else if p>=3 && elapsed>1.0&&!state.committing{
                let t=((100-p) as f64*elapsed/p as f64).ceil() as u64;
                let duration=if t>90{format!("{} min",t.div_ceil(60))}else{format!("{} s",t.div_ceil(5).max(1)*5)};
                eta=format!("{} {} {}",s.text("about"),duration,s.text("left"));
            }
            if s.info.percent!=p||s.info.step!=state.step||s.eta!=eta||s.info.committing!=state.committing{
                s.state=if p<13{State::Checking}else{State::Working};
                s.info=state;s.eta=eta;
                InvalidateRect(h,null(),0);
            }
            return
        }
        let run=self.run.take().unwrap();
        let result=run.task.join().unwrap_or_else(|_|Err("Start Setup again.".into()));
        if self.close_after{
            if let Err(msg)=&result{if msg.contains("left at"){alert(msg)}}
            DestroyWindow(h);
            return
        }
        if let Some(action)=self.pending.take(){self.refresh=false;self.start(action);return}
        if self.refresh{self.refresh=false;self.start(Action::Check);return}
        let s=&mut self.scene;
        if !run.preview{s.focus=Cmd::None;s.hover=Cmd::None;s.pressed=Cmd::None;s.eta.clear();}
        let status=run.w.status.lock().unwrap().clone();
        if status.need!=0{s.info.need=status.need;s.info.free=status.free;}
        if run.preview{
            if let Err(msg)=result{
                s.state=State::Fault;s.info.step=msg;
            }
        }else{
            s.info.committing=false;
            match result{
                Ok(msg) if run.w.o.action==Action::Remove=>{
                    MessageBoxW(h,wide(msg).as_ptr(),wide(&s.settings.name).as_ptr(),MB_OK|MB_ICONINFORMATION);
                    DestroyWindow(h);return
                }
                Ok(msg)=>{
                    s.info.percent=100;s.state=State::Finished;s.existing=true;s.applied_bay=s.bay;
                    s.info.step=if msg.matches('.').count()>1{msg}else{s.text("complete_hint").to_owned()};
                }
                Err(msg)=>{
                    s.state=State::Fault;s.info.step=msg;
                    s.existing=job::existing(&s.to);
                }
            }
        }
        InvalidateRect(h,null(),0);
    }
    unsafe fn close(&mut self,h:HWND,ask:bool){
        if self.paused||self.close_after{return}
        if let Some(run)=&self.run{
            if !run.preview{
                // Do not let the worker publish while the confirmation is open.
                let _gate=run.w.publication.lock().unwrap();
                let cancel=&run.w.cancel;
                if run.w.status.lock().unwrap().committing{self.close_after=true;return}
                if cancel.load(Ordering::Relaxed){self.close_after=true;return}
                if ask{
                    self.paused=true;
                    let answer=MessageBoxW(h,wide(self.scene.text("cancel_confirm")).as_ptr(),
                        wide(&self.scene.settings.name).as_ptr(),MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION);
                    self.paused=false;
                    if answer!=IDYES{return}
                }
                self.close_after=ask;
                cancel.store(true,Ordering::Relaxed);
                return
            }
            run.w.cancel.store(true,Ordering::Relaxed)
        }
        DestroyWindow(h);
    }
    unsafe fn action(&mut self,h:HWND,c:Cmd){
        if !self.scene.controls().contains(&c){return}
        self.scene.focus=Cmd::None;
        match c{
            Cmd::Close|Cmd::Cancel=>self.close(h,false),
            Cmd::Game=>{
                if let Some(g)=pick_game(h,self){
                    self.scene.to=job::default_to(&g,&self.scene.settings);
                    self.scene.game=g;self.scene.bay=job::remembered(&self.scene.to)==Rooms::All;self.scene.applied_bay=self.scene.bay;self.scene.saves=false;self.recheck();
                }
            }
            Cmd::To=>{
                if let Some(p)=select_folder(h,self.scene.text("select_copy"),&self.scene.to){
                    self.scene.to=p;self.scene.bay=job::remembered(&self.scene.to)==Rooms::All;self.scene.applied_bay=self.scene.bay;self.scene.saves=false;self.recheck();
                }
            }
            Cmd::Bay=>{
                self.scene.bay=!self.scene.bay;
                self.recheck();
                self.scene.focus=Cmd::Bay;
            }
            Cmd::Icon=>self.scene.icon=!self.scene.icon,
            Cmd::Saves=>self.scene.saves=!self.scene.saves,
            Cmd::Play=>{
                if let Err(msg)=job::play(&self.scene.to){self.scene.state=State::Fault;self.scene.info.step=msg}
                else{DestroyWindow(h);}
            }
            Cmd::Remove=>{
                let msg=self.scene.text(if self.scene.saves{"delete_confirm"}else{"remove_confirm"});
                if MessageBoxW(h,wide(msg).as_ptr(),wide(&self.scene.settings.name).as_ptr(),MB_YESNO|MB_DEFBUTTON2|MB_ICONWARNING)==IDYES{
                    self.start(Action::Remove);
                }
            }
            Cmd::Install|Cmd::Retry|Cmd::Update=>{
                if self.scene.game.as_os_str().is_empty(){self.action(h,Cmd::Game)}
                else{self.start(if self.scene.existing{Action::Update}else{Action::Install})}
            }
            Cmd::None=>()
        }
        InvalidateRect(h,null(),0);
    }
}
thread_local!{static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
const PICK:u32=WM_APP+1;
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    if msg==WM_DESTROY{PostQuitMessage(0);return 0}
    if msg==WM_ERASEBKGND{return 1}
    APP.with(|slot|{
        // Dialogs and menus can run a nested message loop.
        let Ok(mut guard)=slot.try_borrow_mut() else{
            if msg==WM_CLOSE||msg==WM_TIMER{return 0}
            return DefWindowProcW(hwnd,msg,wp,lp)
        };
        let Some(app)=guard.as_mut() else{return DefWindowProcW(hwnd,msg,wp,lp)};
        match msg{
            WM_PAINT=>{
                let mut ps=PAINTSTRUCT::default();
                let dc=BeginPaint(hwnd,&mut ps);
                if let Some(canvas)=draw(&app.scene,app.dpi){
                    BitBlt(dc,0,0,canvas.w,canvas.h,canvas.dc,0,0,SRCCOPY);
                }
                EndPaint(hwnd,&ps);0
            }
            WM_DPICHANGED=>{
                app.dpi=wp as u16 as u32;
                let rc=*(lp as *const RECT);
                let (w,h)=size(app.dpi);
                SetWindowPos(hwnd,null_mut(),rc.left,rc.top,w,h,SWP_NOZORDER|SWP_NOACTIVATE);
                InvalidateRect(hwnd,null(),0);0
            }
            WM_TIMER=>{app.tick(hwnd);0}
            WM_CLOSE=>{app.close(hwnd,true);0}
            PICK=>{app.action(hwnd,Cmd::Game);0}
            WM_MOUSEMOVE=>{
                let c=app.scene.hit(app.dpi,lp);
                if c!=app.scene.hover{app.scene.hover=c;InvalidateRect(hwnd,null(),0);}
                SetCursor(LoadCursorW(null_mut(),if c==Cmd::None{IDC_ARROW}else{IDC_HAND}));
                0
            }
            WM_LBUTTONDOWN=>{
                app.scene.pressed=app.scene.hit(app.dpi,lp);
                SetCapture(hwnd);InvalidateRect(hwnd,null(),0);0
            }
            WM_LBUTTONUP=>{
                ReleaseCapture();
                let c=app.scene.hit(app.dpi,lp);
                let down=std::mem::take(&mut app.scene.pressed);
                if c==down&&c!=Cmd::None{app.action(hwnd,c)}
                InvalidateRect(hwnd,null(),0);0
            }
            WM_KEYDOWN=>{
                let controls=app.scene.controls();
                match wp as u16{
                    VK_ESCAPE=>app.close(hwnd,true),
                    VK_TAB if !controls.is_empty()=>{
                        let n=controls.len();
                        let rev=GetKeyState(VK_SHIFT as i32)<0;
                        let i=controls.iter().position(|&c|c==app.scene.focus);
                        app.scene.focus=controls[if rev{(i.unwrap_or(0)+n-1)%n}else{i.map_or(0,|k|(k+1)%n)}];
                        InvalidateRect(hwnd,null(),0);
                    }
                    VK_RETURN|VK_SPACE if !controls.is_empty()=>{
                        let c=if app.scene.focus==Cmd::None{*controls.last().unwrap()}else{app.scene.focus};
                        if !(c==Cmd::Cancel&&app.scene.focus==Cmd::None){app.action(hwnd,c)}
                    }
                    _=>()
                }
                0
            }
            _=>DefWindowProcW(hwnd,msg,wp,lp),
        }
    })
}
unsafe fn size(dpi:u32)->(i32,i32){
    let mut rc=RECT{left:0,top:0,right:px(dpi,WIDTH),bottom:px(dpi,HEIGHT)};
    AdjustWindowRectExForDpi(&mut rc,STYLE,0,0,dpi);
    (rc.right-rc.left,rc.bottom-rc.top)
}
#[link(name="dwmapi",kind="raw-dylib")]
extern "system"{fn DwmSetWindowAttribute(hwnd:HWND,attr:u32,value:*const i32,size:u32)->i32;}
pub fn run(){
    let mut scene=match load(){Ok(s)=>s,Err(e)=>{
        let mut s=Scene::new(Settings::default_file(),None);
        s.info.step=e;s.state=State::Fault;s
    }};
    let title=wide(format!("{}  ·  Setup",scene.settings.name));
    let bad=if scene.state==State::Fault{Some(std::mem::take(&mut scene.info.step))}else{None};
    let mut app=App::new(scene);
    let choose=app.games.is_empty()&&bad.is_none();
    if let Some(msg)=bad{app.scene.info.step=msg;app.scene.state=State::Fault}
    unsafe{
        let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let dpi=GetDpiForSystem().max(96);app.dpi=dpi;
        let (w,h)=size(dpi);
        let class=wide("LightboxPhoenixSetup");
        let inst=GetModuleHandleW(null());
        let wc=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:inst,lpszClassName:class.as_ptr(),
            hCursor:LoadCursorW(null_mut(),IDC_ARROW),hIcon:LoadIconW(null_mut(),IDI_APPLICATION),..Default::default()};
        RegisterClassW(&wc);
        let window=CreateWindowExW(0,class.as_ptr(),title.as_ptr(),STYLE,
            ((GetSystemMetrics(SM_CXSCREEN)-w)/2).max(0),((GetSystemMetrics(SM_CYSCREEN)-h)/2).max(0),
            w,h,null_mut(),null_mut(),inst,null());
        if window.is_null(){alert("Start Setup from your desktop session.");CoUninitialize();return}
        let on=1i32;
        if DwmSetWindowAttribute(window,20,&on,4)!=0{DwmSetWindowAttribute(window,19,&on,4);}
        app.dpi=GetDpiForWindow(window).max(96);
        APP.with(|a|*a.borrow_mut()=Some(app));
        SetTimer(window,1,140,None);
        ShowWindow(window,SW_SHOWNORMAL);UpdateWindow(window);
        if choose{PostMessageW(window,PICK,0,0);}
        let mut msg=MSG::default();
        while GetMessageW(&mut msg,null_mut(),0,0)>0{
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        APP.with(|a|a.borrow_mut().take());
        CoUninitialize();
    }
}



#[cfg(test)]
mod room_controls {
    use super::*;
    #[test]
    fn selecting_a_different_layout_requires_update() {
        let mut s=Scene::new(Settings::default_file(),None);
        assert!(s.bay && s.controls().contains(&Cmd::Bay));
        assert_eq!(s.text(Cmd::Bay.name()),"Add the new cargo bay");
        s.existing=true;
        s.state=State::Existing;
        for applied in [true,false] {
            s.applied_bay=applied;
            s.bay=applied;
            assert!(s.controls().contains(&Cmd::Play));
            s.bay=!applied;
            assert!(!s.controls().contains(&Cmd::Play));
            assert!(s.controls().contains(&Cmd::Update));
            assert!(s.icon && !s.saves);
        }
        s.state=State::Working;
        assert!(!s.controls().contains(&Cmd::Bay));
    }
}
