//! Provider order is Claude, Antigravity, Codex. Activity and card preference are independent.
use std::path::Path;
use std::fs;

#[derive(Default)]
pub struct Cast {
    pub primary: usize,
    pub fixed: Option<usize>,
    pub lead: usize,
    pub old: usize,
    pub changed: Option<f64>,
    pub live: [bool; 3],
    weight: [f64; 3],
    last: f64,
    auto: usize,
    initialized: bool,
}

impl Cast {
    pub fn load(dir: &Path) -> Self {
        let fixed = fs::read_to_string(dir.join("provider.txt")).ok()
            .and_then(|s| s.trim().parse::<usize>().ok()).filter(|i| *i < 3);
        Self {fixed, ..Self::default()}
    }

    pub fn observe(&mut self,t:f64,now:i64,times:[i64;3],workers:[usize;3],
                   available:[bool;3],wait:bool) {
        let dt = (t-self.last).clamp(0.,5.);
        self.last=t;
        let decay = (-dt/75.).exp();
        self.live = workers.map(|n| n>0);
        for i in 0..3 {
            self.weight[i] *= decay;
            if workers[i]>0 {
                self.weight[i] += dt * (workers[i].min(3) as f64).sqrt();
            }
        }
        let any = self.live.contains(&true);
        let rank = |i:usize| {
            let age = (now-times[i]).max(0) as f64;
            let recent = if times[i]>0 { 9.*(-age/120.).exp() } else {0.};
            self.weight[i]+recent+if self.live[i]{5.}else{0.}
        };
        let best = (0..3).filter(|&i|available[i]).max_by_key(|&i|
            ((rank(i)*100.) as i64, times[i], i==self.auto)).unwrap_or(0);
        if !self.initialized || !available[self.auto] || rank(best)>rank(self.auto)+3.
            || (rank(self.auto)<0.1 && times[best]>times[self.auto]) {
            self.auto=best;
        }
        self.primary = self.fixed.filter(|&i| available[i]).unwrap_or(self.auto);
        let next = if wait {0} else if any {
            (0..3).filter(|&i|self.live[i]).max_by_key(|&i|
                (i==self.auto,(rank(i)*100.) as i64,i==self.lead)).unwrap()
        } else if self.initialized {self.lead} else {self.auto};
        if next != self.lead {
            self.old=self.lead;
            self.changed=Some(t);
            self.lead=next;
        }
        self.initialized=true;
    }
    pub fn progress(&self,t:f64)->f32 {
        self.changed.map_or(1.,|v|((t-v)/0.62).clamp(0.,1.) as f32)
    }
    pub fn followers(&self)->impl Iterator<Item=usize>+'_ {
        (0..3).filter(|&i|i!=self.lead && self.live[i])
    }
}

// A recent conversation write is a proxy for work. Never read the database contents.
pub fn agy_activity() -> i64 {
    let base=crate::readers::user_profile().join(".gemini");
    ["antigravity","antigravity-cli","antigravity-ide"].iter()
        .filter_map(|n|fs::read_dir(base.join(n).join("conversations")).ok())
        .flatten().flatten().filter(|e|matches!(e.path().extension().and_then(|p|p.to_str()),Some("db"|"db-wal"|"pb")))
        .filter_map(|e|e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d|d.as_secs() as i64).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_tracks_sustained_use_and_resists_one_tick_interruptions(){
        let mut c=Cast::default();
        for i in 1..40 { c.observe(i as f64,100+i,[0,0,100+i],[0,0,1],[true;3],false); }
        c.observe(40.,140,[140,0,139],[1,0,0],[true;3],false);
        assert_eq!((c.primary,c.lead),(2,0));
        for i in 41..110 { c.observe(i as f64,100+i,[100+i,0,139],[1,0,0],[true;3],false); }
        assert_eq!(c.primary,0);
    }
    #[test]
    fn manual_card_does_not_change_pet_and_wait_wins(){
        let mut c=Cast::default(); c.fixed=Some(1);
        c.observe(1.,42,[0,0,42],[0,0,1],[true;3],false);
        assert_eq!((c.primary,c.lead),(1,2));
        assert!(c.progress(1.3)>0. && c.progress(1.3)<1.);
        c.observe(2.,43,[43,43,43],[1,1,1],[true;3],true);
        assert_eq!(c.lead,0); assert_eq!(c.followers().collect::<Vec<_>>(),vec![1,2]);
    }
    #[test]
    fn only_older_events_and_unavailable_providers(){
        let mut c=Cast::default(); c.fixed=Some(2);
        c.observe(1.,10000,[100,500,600],[0;3],[true,true,false],false);
        assert_eq!(c.primary,1);
        c.observe(2.,10001,[100,10001,600],[0,1,0],[true,true,false],false);
        assert_eq!(c.lead,1);
    }

    #[test]
    fn weekly_exhaustion_overrides_short_window_and_uses_weekly_reset(){
        let q=crate::quota::Quota{su:0,wu:100,sr:"10:00".into(),wr:"22 Dec 19:00".into(),at:1,pool:None};
        let mut available=q.clone();available.wu=99;
        assert_eq!(available.capped().su,0);
        let gated=q.capped();
        assert_eq!(gated.su,100);
        assert_eq!(gated.sr,gated.wr);
    }
    #[test]
    fn cards_keep_their_places_whatever_leads(){
        let mut s=crate::scene::Scene::new(920,1);
        s.cast.primary=2;
        let q=crate::quota::Quota{su:0,wu:0,sr:String::new(),wr:String::new(),at:1,pool:None};
        s.codex=Some(q.clone());s.extra=Some(q.clone());
        s.profiles=vec![("a".into(),q.clone()),("b".into(),q)];
        assert_eq!(s.panel(),392); assert_eq!(s.span(2),190.);
        s.vis=1.;s.overview_until=1.;
        for lead in 0..3 {
            s.cast.primary=lead;
            assert_eq!(s.cards(),[0,2,1]);
            assert_eq!(s.profile_at(905),None);assert_eq!(s.profile_at(683),Some(1));
        }
    }
}
