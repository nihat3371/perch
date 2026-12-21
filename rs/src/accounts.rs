//! Local, read-only Codex telemetry. Never store raw transcript data.
use std::{fs,io::{Read,Seek,SeekFrom},path::{Path,PathBuf},sync::mpsc::{self,Receiver,SyncSender},time::{Duration,Instant,SystemTime}};
use serde_json::Value;
use crate::{quota::Quota,time_util::{format_local_reset,now_unix_secs},lang::t};

#[derive(Clone,Default,Debug,PartialEq)]
struct Snapshot {at:i64, rows:[Option<(i32,i64)>;2]}
impl Snapshot {
 fn parse(v:&Value,at:i64)->Option<Self>{
    if v.get("limit_id").and_then(Value::as_str).is_some_and(|x|x!="codex"){return None}
    let mut s=Self{at,..Default::default()};
    for k in ["primary","secondary"] {
        let r=&v[k];
        let i=match r["window_minutes"].as_i64(){Some(300)=>0,Some(10080)=>1,_=>continue};
        if let (Some(u),Some(rt))=(r["used_percent"].as_f64(),r["resets_at"].as_i64()){
          if (0.0..=100.0).contains(&u) && rt>at && rt-at<=8*86400 {s.rows[i]=Some((u.round() as i32,rt));}
        }
    }
    s.rows.iter().any(Option::is_some).then_some(s)
 }
 fn quota(&self,now:i64)->Quota{
    let row=|i:usize|self.rows[i].filter(|(_,r)|*r>now).map(|(u,r)|(u,format_local_reset(r,i==1))).unwrap_or((-1,String::new()));
    let (su,sr)=row(0);let (wu,wr)=row(1);
    Quota{su,sr,wu,wr,at:self.at,pool:None}.capped()
 }
}
fn timestamp(s:&str)->Option<i64>{
 use windows_sys::Win32::{Foundation::SYSTEMTIME,System::Time::SystemTimeToFileTime};
 if !s.ends_with('Z')||s.len()<20{return None}
 let n=|a,b|s.get(a..b)?.parse::<u16>().ok();
 let st=SYSTEMTIME{wYear:n(0,4)?,wMonth:n(5,7)?,wDay:n(8,10)?,wHour:n(11,13)?,wMinute:n(14,16)?,wSecond:n(17,19)?,wDayOfWeek:0,wMilliseconds:0};
 unsafe{let mut ft=std::mem::zeroed();if SystemTimeToFileTime(&st,&mut ft)==0{return None}
 Some((((ft.dwHighDateTime as u64)<<32 | ft.dwLowDateTime as u64)/10000000) as i64-11644473600)}
}

#[derive(Default)]
struct Tail {offset:u64, modified:Option<SystemTime>,at:i64,active:bool,done:i64,limits:Snapshot}
impl Tail {
 fn event(&mut self,line:&[u8],now:i64){
    if line.len()>32768{return}
    let Ok(s)=std::str::from_utf8(line) else{return};
    if !s.contains("\"event_msg\"")||!["token_count","task_started","task_complete","turn_aborted","turn_started","turn_complete"].iter().any(|k|s.contains(k)){return}
    let Ok(v)=serde_json::from_str::<Value>(s) else{return};
    if v["type"]!="event_msg"{return}
    let Some(at)=v["timestamp"].as_str().and_then(timestamp) else{return};
    if at>now+60 || at<self.at{return}
    let p=&v["payload"];
    match p["type"].as_str(){
     Some("task_started"|"turn_started")=>{self.active=true; self.done=0},
     Some("task_complete"|"turn_complete")=>{self.active=false;self.done=at},
     Some("turn_aborted")=>{self.active=false;self.done=0},
     Some("token_count")=>{
        if let Some(l)=Snapshot::parse(&p["rate_limits"],at){self.limits=l;}
        if self.done==0 && self.at==0 {self.active=true;}
     }
     _=>return,
    }
    self.at=at;
 }
 fn read(&mut self,path:&Path,now:i64,buf:&mut Vec<u8>){
    let Ok(meta)=fs::metadata(path) else{return};
    let m=meta.modified().ok();let len=meta.len();
    if self.offset==len && self.modified==m{return}
    if len<=self.offset{*self=Self::default()}
    let Ok(mut file)=fs::File::open(path) else{return};
    let start=self.offset.max(len.saturating_sub(192*1024));
    if file.seek(SeekFrom::Start(start)).is_err(){return}
    buf.clear();
    if file.take(len-start).read_to_end(buf).is_err(){return}
    let Some(end)=buf.iter().rposition(|b|*b==b'\n') else{return};
    for line in buf[..end].split(|b|*b==b'\n'){self.event(line,now)}
    self.offset=start+end as u64+1;self.modified=m;
 }
}

#[derive(Clone,Debug,Default,PartialEq)]
pub struct Account{pub name:String, pub active:usize,pub done:i64,pub recent:i64,effort:u32,limits:Snapshot}
impl Account{
 pub fn quota(&self)->Quota{self.limits.quota(now_unix_secs())}
 pub fn summary(&self)->String{
    let q=self.quota();
    let pct=|u|if u<0{"—".to_string()}else{crate::lang::pct(100-u)};
    let age=if q.at>0{format!("  ·  {}",q.age_text())}else{String::new()};
    format!("{}  ·  {} {}  ·  {} {}{}{}",self.name,t("5h","5s"),pct(q.su),t("wk","hf"),pct(q.wu),age,if self.active>0{format!("  ×{}",self.active)}else{String::new()})
 }
}
fn roots()->Vec<(String,PathBuf)>{
 let mut out=vec![];
 let mut add=|name:String,home:PathBuf|{
    let dir=home.join("sessions");
    if dir.is_dir()&&!out.iter().any(|(_,p):&(String,PathBuf)|p==&dir)&&out.len()<32{out.push((name,dir))}
 };
 add("default".into(),crate::readers::user_profile().join(".codex"));
 if let Some(local)=std::env::var_os("LOCALAPPDATA"){
   if let Ok(list)=fs::read_dir(PathBuf::from(local).join("CodexProfiles")){
    for e in list.flatten(){add(e.file_name().to_string_lossy().into_owned(),e.path().join("codex-home"))}
   }
 }
 if let Some(h)=std::env::var_os("CODEX_HOME"){add("custom".into(),h.into())}
 out.sort();out
}
fn recent(dir:&Path)->Vec<PathBuf>{
 let mut paths=vec![];
 let mut dirs=vec![dir.to_owned()];
 for _ in 0..3{
    dirs=dirs.iter().filter_map(|p|fs::read_dir(p).ok()).flatten().flatten()
       .filter(|e|e.file_name().to_string_lossy().chars().all(|c|c.is_ascii_digit()) && e.file_type().is_ok_and(|x|x.is_dir())).map(|e|e.path()).collect();
    dirs.sort_unstable_by(|a,b|b.cmp(a));dirs.truncate(10);
 }
 for day in dirs{
    for e in fs::read_dir(day).into_iter().flatten().flatten(){
     if !e.file_name().to_string_lossy().starts_with("rollout-")||e.path().extension().is_none_or(|x|x!="jsonl"){continue}
     if let Ok(m)=e.metadata().and_then(|x|x.modified()){paths.push((m,e.path()))}
    }
 }
 paths.sort_unstable_by(|a,b|b.0.cmp(&a.0));
 paths.into_iter().take(12).map(|x|x.1).collect()
}
#[derive(Default)]
struct Scan {files:std::collections::BTreeMap<PathBuf,Tail>,groups:Vec<(String,Vec<PathBuf>)>,buf:Vec<u8>,last:Option<Instant>}
impl Scan{
 fn poll(&mut self,force:bool)->Vec<Account>{
   if force||self.last.is_none_or(|x|x.elapsed().as_secs()>=24){
    self.groups=roots().into_iter().map(|(name,dir)|(name,recent(&dir))).collect();
    self.files.retain(|p,_|self.groups.iter().any(|(_,paths)|paths.contains(p)));
    self.last=Some(Instant::now());
   }
   let now=now_unix_secs();let mut out=Vec::new();
   for (name,paths) in &self.groups{
    let mut a=Account{name:name.clone(),..Default::default()};
    for p in paths{
     let f=self.files.entry(p.clone()).or_default();f.read(p,now,&mut self.buf);
     if f.active&&now-f.at<900{a.active+=1}
     a.done=a.done.max(f.done);a.recent=a.recent.max(f.at);
     if f.limits.at>a.limits.at{a.limits=f.limits.clone()}
    }
    out.push(a);
   }
   self.buf.clear();out
 }
}
pub struct Monitor{
 pub rows:Vec<Account>,pub mode:String, pub pinned:bool,
 pub agy:i64, tx:SyncSender<(bool,bool)>,rx:Receiver<(Vec<Account>,i64)>,last:Option<Instant>
}
impl Monitor{
 pub fn new(dir:&Path)->Self{
   let (tx,req)=mpsc::sync_channel(1);let (result,rx)=mpsc::sync_channel(1);
   std::thread::spawn(move||{
    let mut scan=Scan::default();
    while let Ok((force,enabled))=req.recv(){
        let rows=if enabled {scan.poll(force)} else {Vec::new()};
        if result.send((rows,crate::cast::agy_activity())).is_err(){break}
    }
   });
   let pref=fs::read_to_string(dir.join("accounts.txt")).unwrap_or_default();
   Self{agy:0,rows:Vec::new(),mode:pref.lines().next().unwrap_or("*").into(),pinned:pref.lines().nth(1)==Some("pin"),tx,rx,last:None}
 }
 pub fn save(&self,dir:&Path){
    let _=crate::status::atomic_write(&dir.join("accounts.txt"),format!("{}\n{}",self.mode,if self.pinned{"pin"}else{"hover"}).as_bytes());
 }
 pub fn selected(&self)->Option<&Account>{
    // Auto: the profile in use, else the one with the most left, else the one that comes back first
    if self.mode=="*"{self.rows.iter().max_by_key(|x|{
        let q=x.quota();
        let left=|u:i32|if u<0{-1}else{100-u};
        let (s,w)=(left(q.su),left(q.wu));
        let avail=if s<0&&w<0{-1}else if s<0{w}else if w<0{s}else{s.min(w)};
        let back=q.back_at().unwrap_or(i64::MAX);
        (x.active>0,avail,std::cmp::Reverse(back),x.recent)
    })}
    else{self.rows.iter().find(|x|self.mode==format!("+{}",x.name))}
 }
 pub fn tick(&mut self,force:bool)->bool{
    if self.mode=="-"{self.rows.clear();}
    if force||self.last.is_none_or(|x|x.elapsed()>=Duration::from_secs(3)){
      if self.tx.try_send((force,self.mode!="-")).is_ok(){self.last=Some(Instant::now())}
    }
    if let Ok((mut v,agy))=self.rx.try_recv(){
        let changed=self.agy!=agy||self.rows!=v;
        self.agy=agy;
        if self.mode=="-"{v.clear();}
        for row in &mut v {
            let past=self.rows.iter().find(|a|a.name==row.name).map_or(0,|a|a.effort);
            row.effort=past*96/100+row.active.min(3) as u32 * 100;
        }
        let changed=changed || self.rows!=v;
        self.rows=v;return changed||force}
    force
 }
}
pub fn diagnose(dir:&Path)->i32{
 let mut scan=Scan::default();let users=scan.poll(true);
 let mut lines=vec![format!("Codex profiles: {}",users.len())];
 lines.extend(users.iter().map(Account::summary));
 lines.push(format!("Claude CLI: {} | agy: {} | Claude cache: {}",crate::readers::user_profile().join(".local/bin/claude.exe").exists(),crate::readers::has_agy(),Quota::load(dir).is_some()));
 for q in [("Claude",Quota::load(dir)),("Gemini",Quota::load_extras(dir))]{if let (n,Some(q))=q{lines.extend(crate::window::quota_lines(n,&q))}}
 let extras=fs::read_to_string(dir.join("extras.json")).ok().and_then(|x|serde_json::from_str::<Value>(&x).ok()).unwrap_or_default();
 if let Some(e)=extras["last_error"].as_str(){lines.push(format!("Last agy read failed: {e}"))}
 crate::status::write_stdout_bytes((lines.join("\r\n")+"\r\n").as_bytes());0
}
#[cfg(test)]
mod review {
    use super::*;
    use serde_json::json;
    const NOW:i64=1704067200;
    fn frame(kind:&str)->String{json!({"timestamp":"2024-01-01T00:00:00.000Z","type":"event_msg","payload":{"type":kind}}).to_string()}
    #[test]
    fn parse_codex_and_expire_each_window(){
        let v=json!({"limit_id":"codex","secondary":{"window_minutes":300,"used_percent":15.2,"resets_at":NOW+100},"primary":{"window_minutes":10080,"used_percent":89,"resets_at":NOW+600000}});
        let s=Snapshot::parse(&v,NOW).unwrap();let q=s.quota(NOW);
        assert_eq!((q.su,q.wu),(15,89));assert_eq!(s.quota(NOW+100).su,-1);
        assert_eq!(s.quota(NOW+100).wu,89);
    }
    #[test]
    fn ignore_wrong_limit_id_and_invalid_values(){
        for v in [json!({"limit_id":"premium","primary":{"window_minutes":300,"used_percent":99,"resets_at":NOW+55}}),json!({"primary":{"window_minutes":300,"used_percent":101,"resets_at":NOW+40}}),json!({"primary":null}),json!({"primary":{"window_minutes":60,"used_percent":33,"resets_at":NOW+50}})]{
            assert!(Snapshot::parse(&v,NOW).is_none());
        }
    }
    #[test]
    fn rejects_bad_date_and_ignores_messages(){
        let mut f=Tail::default();
        f.event(br#"{"timestamp":"2024-01-01T00:00:00Z","type":"response_item","payload":{"type":"task_started"}}"#,NOW);
        assert_eq!(f.at,0);assert!(timestamp("bad").is_none());assert!(timestamp("2026-02-31T00:00:00Z").is_none());
    }
    #[test]
    fn start_complete_abort_and_tail(){
        let mut f=Tail::default();let mut buf=vec![];
        let p=std::env::temp_dir().join(format!("perch-test-{}.jsonl",std::process::id()));
        let start=frame("task_started");
        fs::write(&p,format!("{start}\n{{")).unwrap();f.read(&p,NOW,&mut buf);
        assert!(f.active);assert_eq!(f.offset,start.len() as u64+1);
        fs::write(&p,format!("{start}\n{}\n",frame("task_complete"))).unwrap();
        f.read(&p,NOW,&mut buf);assert!(!f.active);assert_eq!(f.done,NOW);
        fs::write(&p,format!("{}\n",frame("turn_aborted"))).unwrap();
        f.read(&p,NOW,&mut buf);assert!(!f.active);assert_eq!(f.done,0);
        fs::remove_file(p).unwrap()
    }
    #[test]
    fn profile_selection_does_not_fall_back_to_another_account(){
        let dir=std::env::temp_dir().join("empty-perch-test-dir");
        let mut m=Monitor::new(&dir);
        m.rows=vec![Account{name:"work".into(),active:1,..Default::default()},Account{name:"home".into(),recent:23,..Default::default()}];
        assert_eq!(m.selected().unwrap().name,"work");
        m.mode="+home".into();assert_eq!(m.selected().unwrap().name,"home");
        m.mode="+gone".into();assert!(m.selected().is_none());
        m.mode="-".into();m.tick(true);assert!(m.rows.is_empty());
    }
    #[test]
    fn late_probe_cannot_replace_status(){
        let dir=std::env::temp_dir().join(format!("perch-lock-{}",std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(crate::status::publish(&dir,b"fresh",None));
        assert!(!crate::status::publish(&dir,b"late",Some(&None)));
        assert_eq!(fs::read(dir.join("usage.json")).unwrap(),b"fresh");
        fs::remove_file(dir.join("usage.json")).unwrap();fs::remove_file(dir.join("usage.lock")).unwrap();fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn card_footprint(){
        let mut s=crate::scene::Scene::new(920,1);assert_eq!(s.panel(),202);
        s.codex=Some(Snapshot::default().quota(NOW));assert_eq!(s.panel(),202);
        s.pin=true;assert_eq!(s.panel(),392);s.extra=s.codex.clone();s.vis=1.;assert_eq!(s.panel(),582);
    }

    #[test]
    fn overview_hit_targets_match_left_to_right_draw_order() {
        let mut s = crate::scene::Scene::new(920,1);
        let q = Snapshot::default().quota(NOW);
        s.codex = Some(q.clone());
        s.extra = Some(q.clone());
        s.profiles = vec![("a".into(),q.clone()),("b".into(),q.clone()),("c".into(),q)];
        s.vis = 1.;
        s.overview_until = 1.;
        assert_eq!(s.panel(),794);
        for x in 0..920 {
            let target = match x {330..=457=>Some(0),464..=591=>Some(1),598..=725=>Some(2),_=>None};
            assert_eq!(s.profile_at(x),target,"x={x}");
        }
        s.t = 1.1;
        assert_eq!(s.panel(),582);
        assert_eq!(s.profile_at(500),None);
        s.profiles.pop();
        s.overview_until = 2.;
        assert_eq!(s.profile_at(500),Some(0));
        s.profiles.pop();
        assert!(!s.overview());
    }
}
