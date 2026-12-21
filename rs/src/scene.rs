use crate::lang;
use crate::quota::Quota;
use crate::time_util::local_hour;

pub const S: i32 = 3;
pub const SW: i32 = 14 * S;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
    pub fn mix(self, d: i32) -> Self {
        let clamp = |v: u8| (v as i32 + d).clamp(0, 255) as u8;
        Self {
            r: clamp(self.r),
            g: clamp(self.g),
            b: clamp(self.b),
        }
    }
}

pub const BODY: Rgb = Rgb::new(217, 119, 87);
pub const LEG: Rgb = Rgb::new(170, 88, 62);
pub const EYE: Rgb = Rgb::new(28, 22, 20);
pub const CONF: [Rgb; 5] = [
    Rgb::new(217, 119, 87),
    Rgb::new(250, 200, 70),
    Rgb::new(108, 191, 108),
    Rgb::new(110, 170, 240),
    Rgb::new(230, 120, 190),
];
pub const NAMES: [&str; 2] = ["Claude", "Gemini"];
pub const SPIN: [char; 10] = ['·', '✢', '✳', '✶', '✻', '✽', '✻', '✶', '✳', '✢'];

pub fn think_words() -> &'static [&'static str] {
    if lang::is_tr() {
        &[
            "Düşünüyor",
            "Kafa yoruyor",
            "Demleniyor",
            "Kurcalıyor",
            "Tasarlıyor",
            "Çözüyor",
            "Hesaplıyor",
            "Plan kuruyor",
        ]
    } else {
        &[
            "Thinking",
            "Pondering",
            "Brewing",
            "Tinkering",
            "Designing",
            "Solving",
            "Computing",
            "Plotting",
        ]
    }
}

fn idle_lines() -> &'static [&'static str] {
    if lang::is_tr() {
        &[
            "Bugün ne yapıyoruz?",
            "Çay demledim",
            "Bir şey lazımsa buradayım",
            "Hmm…",
            "Kod yazalım mı?",
            "Biraz sıkıldım",
            "Mola iyidir",
            "Ekranın çok güzel",
            "Su içmeyi unutma",
        ]
    } else {
        &[
            "What are we making today?",
            "I made tea",
            "I'm here if you need me",
            "Hmm…",
            "Shall we write some code?",
            "A little bored",
            "Breaks are good",
            "Nice screen",
            "Drink some water",
        ]
    }
}

fn full_lines() -> &'static [&'static str] {
    if lang::is_tr() {
        &[
            "Kota fulle, hadi iş yapalım!",
            "Depo dolu, ne yapıyoruz?",
            "Bütün kota bizim, başlayalım mı?",
        ]
    } else {
        &[
            "Full tank, let's build!",
            "Quota's full, what are we making?",
            "All quota, no work? Let's go!",
        ]
    }
}

fn pet_lines() -> &'static [&'static str] {
    if lang::is_tr() {
        &["Hihi", "Mrr ♥", "Gıdıklanıyorum!", "Yine yap!", "♥"]
    } else {
        &["Hehe", "Purr ♥", "That tickles!", "Again!", "♥"]
    }
}

pub fn tool_text(tool: &str) -> &'static str {
    if tool.starts_with("mcp__Claude_Browser") || tool.starts_with("mcp__claude-in-chrome") {
        return lang::t("Browsing", "Tarayıcıda geziyor");
    }
    if tool.starts_with("mcp__computer-use") {
        return lang::t("Looking at your screen", "Ekranına bakıyor");
    }
    match tool {
        "Bash" | "PowerShell" => lang::t("Running commands", "Terminalde koşturuyor"),
        "Edit" | "Write" | "NotebookEdit" => lang::t("Writing code", "Kod yazıyor"),
        "Read" => lang::t("Reading files", "Dosya okuyor"),
        "Grep" | "Glob" => lang::t("Searching", "Arıyor"),
        "WebSearch" | "WebFetch" => lang::t("Searching the web", "Webde araştırıyor"),
        "Agent" | "Task" => lang::t("Called a helper", "Yardımcı çağırdı"),
        "Monitor" => lang::t("Keeping watch", "Nöbet tutuyor"),
        _ => {
            if tool.starts_with("mcp__") {
                lang::t("Using a tool", "Araç kullanıyor")
            } else {
                lang::t("Working", "Çalışıyor")
            }
        }
    }
}

/// Exact .NET Framework System.Random (Knuth subtractive generator) so --shot matches C# 1:1.
pub struct NetRandom {
    inext: usize,
    inextp: usize,
    seed_array: [i32; 56],
}

impl NetRandom {
    const MBIG: i32 = i32::MAX;
    const MSEED: i32 = 161_803_398;

    pub fn new(seed: i32) -> Self {
        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN {
            i32::MAX
        } else {
            seed.abs()
        };
        let mut mj = Self::MSEED - subtraction;
        seed_array[55] = mj;
        let mut mk = 1i32;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            seed_array[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += Self::MBIG;
            }
            mj = seed_array[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                seed_array[i] = seed_array[i].wrapping_sub(seed_array[1 + (i + 30) % 55]);
                if seed_array[i] < 0 {
                    seed_array[i] += Self::MBIG;
                }
            }
        }
        Self {
            inext: 0,
            inextp: 21,
            seed_array,
        }
    }

    fn internal_sample(&mut self) -> i32 {
        let mut loc_inext = self.inext + 1;
        if loc_inext >= 56 {
            loc_inext = 1;
        }
        let mut loc_inextp = self.inextp + 1;
        if loc_inextp >= 56 {
            loc_inextp = 1;
        }
        let mut ret = self.seed_array[loc_inext] - self.seed_array[loc_inextp];
        if ret == Self::MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret += Self::MBIG;
        }
        self.seed_array[loc_inext] = ret;
        self.inext = loc_inext;
        self.inextp = loc_inextp;
        ret
    }

    pub fn next_double(&mut self) -> f64 {
        (self.internal_sample() as f64) * (1.0 / (Self::MBIG as f64))
    }

    pub fn next_max(&mut self, max_val: usize) -> usize {
        (self.next_double() * (max_val as f64)) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Rect,
    Char(&'static str),
    Bubble,
    Pop,
}

pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub life: f32,
    pub max: f32,
    pub size: f32,
    pub c: Rgb,
    pub kind: PartKind,
    pub fall: bool,
    pub wobble: f32,
}

pub struct DropBadge {
    pub card: usize,
    pub row: usize,
    pub amount: i32,
    pub at: f64,
}

#[derive(Clone, Copy)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

pub fn ease(v: f32) -> f32 {
    v * v * (3.0 - 2.0 * v)
}

pub fn clamp_f32(v: f64, a: f64, b: f64) -> f32 {
    v.max(a).min(b) as f32
}

pub struct Scene {
    /// Claude, Antigravity: 0 fine, 1 needs setup, 2 folder not trusted, 3 signed out
    pub trouble: [u8; 2],
    pub cast: crate::cast::Cast,
    pub width: i32,
    pub height: i32,
    pub state: String,
    pub detail: String,
    pub busy: i32,
    pub q: Option<Quota>,
    pub codex: Option<Quota>,
    pub profiles: Vec<(String, Quota)>,
    pub selected: usize,
    pub overview_until: f64,
    pub pin: bool,
    pub extra: Option<Quota>,
    pub refreshing: bool,
    pub extra_refreshing: bool,
    pub focus: bool,
    pub yawn_to_sleep: bool,
    pub bubbles_left: u8,
    pub next_bubble: f64,
    pub star_x: f32,
    pub drops: Vec<DropBadge>,
    pub has_mouse: bool,
    pub hover: bool,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub night_override: Option<bool>,
    pub t: f64,
    pub mx: f64,
    pub tx: f64,
    pub dir: f64,
    pub act: String,
    pub act_start: f64,
    pub act_until: f64,
    pub say_until: f64,
    pub next_say: f64,
    pub done_at: f64,
    pub pet_at: f64,
    pub away_since: f64,
    pub bf_phase: f64,
    pub was_near: bool,
    pub say: Option<String>,
    pub bf_x: f32,
    pub bf_y: f32,
    pub bf_dir: f32,
    pub parts: Vec<Particle>,
    pub extra_until: f64,
    pub vis: f32,
    pub stars: [(f32, f32); 22],
    rnd: NetRandom,
}

impl Scene {
    pub fn new(w: i32, seed: i32) -> Self {
        let mut sr = NetRandom::new(7);
        let mut stars = [(0.0f32, 0.0f32); 22];
        for s in &mut stars {
            let x = (sr.next_double() as f32) * ((w - 470) as f32);
            let y = 2.0 + (sr.next_double() as f32) * 22.0;
            *s = (x, y);
        }
        Self {
            trouble: [0; 2],
            cast: Default::default(), width: w,
            height: 40,
            state: "sleep".to_string(),
            detail: String::new(),
            busy: 0,
            q: None,
            codex: None, profiles: Vec::new(), selected: 0, overview_until: 0.,pin:false,
            extra: None,
            refreshing: false,
            extra_refreshing: false,
            focus: false,
            yawn_to_sleep: false,
            bubbles_left: 0,
            next_bubble: 0.0,
            star_x: 100.0,
            drops: Vec::new(),
            has_mouse: false,
            hover: false,
            mouse_x: 0.0,
            mouse_y: 0.0,
            night_override: None,
            t: 0.0,
            mx: 80.0,
            tx: 80.0,
            dir: 1.0,
            act: "stand".to_string(),
            act_start: 0.0,
            act_until: 4.0,
            say_until: 0.0,
            next_say: 45.0,
            done_at: -99.0,
            pet_at: -99.0,
            away_since: -99.0,
            bf_phase: 0.0,
            was_near: false,
            say: None,
            bf_x: 0.0,
            bf_y: 0.0,
            bf_dir: 0.0,
            parts: Vec::new(),
            extra_until: 0.0,
            vis: 0.0,
            stars,
            rnd: NetRandom::new(seed),
        }
    }

    pub fn overview(&self) -> bool {
        self.profiles.len() > 1 && self.t < self.overview_until && self.vis >= 0.99
    }

    pub fn profile_at(&self, x: i32) -> Option<usize> {
        let dx = self.width - 195 - x;
        if !self.overview() || dx < 0 || dx % 134 >= 128 { return None; }
        let i = (dx / 134) as usize;
        (i < self.profiles.len()).then(|| self.profiles.len() - 1 - i)
    }

    pub fn panel(&self) -> i32 {
        (12. + self.cards().into_iter().map(|i|self.span(i)).sum::<f32>()) as i32
    }

    pub fn cards(&self) -> [usize;3] {
        // Right to left. A fixed order: cards must not trade places while the user reads them.
        [0,2,1]
    }

    pub fn span(&self,i:usize) -> f32 {
        if (i==2 && self.codex.is_none()) || (i==1 && self.extra.is_none()) {return 0.;}
        if i==2 && self.overview(){return 134.*self.profiles.len() as f32;}
        if i==self.cast.primary || i==0 || (i==2 && self.pin) {190.} else {190.*ease(self.vis)}
    }

    pub fn lead_x(&self) -> f32 {
        let min = 2.+self.cast.followers().count() as f32*39.;
        (self.mx as f32).max(min).min((self.width-self.panel()-SW-2) as f32)
    }

    pub fn pet_quota(&self)->Option<&Quota>{
        match self.cast.lead {1=>self.extra.as_ref(),2=>self.codex.as_ref(),_=>self.q.as_ref()}
    }

    pub fn show_extra(&mut self, secs: f64) {
        self.extra_until = self.extra_until.max(self.t + secs);
    }

    fn lo(&self) -> f32 {
        6.0
    }

    fn hi(&self) -> f32 {
        (self.width - self.panel() - SW - 20) as f32
    }

    pub fn night(&self) -> bool {
        if let Some(n) = self.night_override {
            return n;
        }
        let h = local_hour();
        h >= 21 || h < 6
    }

    pub fn calm(&self) -> bool {
        let still = if self.focus {
            !matches!(self.state.as_str(), "think" | "tool" | "wait")
        } else {
            self.state == "sleep" && !self.yawn_to_sleep
        };
        still && self.cast.progress(self.t)>=1.
            && self.parts.is_empty()
            && (self.focus || self.say.is_none())
            && self.vis == 0.0
    }

    pub fn set_focus(&mut self, on: bool) {
        if on == self.focus {
            return;
        }
        self.focus = on;
        if on {
            self.yawn_to_sleep = false;
            self.bubbles_left = 0;
            self.drops.clear();
            self.say = None;
            if matches!(self.state.as_str(), "idle" | "sleep" | "tool" | "done") {
                self.act = "focus".to_string();
            }
        } else if self.state == "sleep" {
            self.act = "sleep".to_string();
        } else if self.state == "idle" {
            self.act = "stand".to_string();
            self.act_until = self.t + 2.0;
        }
    }

    pub fn mascot_rect(&self) -> RectI {
        RectI {
            x: self.lead_x() as i32 - 2,
            y: self.height - 32,
            w: SW + 4,
            h: 30,
        }
    }

    pub fn set_state(&mut self, st: &str, det: &str) {
        if st == "done" && self.state != "done" {
            self.done_at = self.t;
            if !self.focus {
                self.confetti();
            }
        }
        if st == "sleep" && self.state == "idle" && !self.focus {
            self.state = "sleep".to_string();
            self.detail = det.to_string();
            self.yawn_to_sleep = true;
            self.force_act("yawn", 1.5);
            return;
        }
        if st != "sleep" {
            self.yawn_to_sleep = false;
        }
        if st == "idle" && self.state != "idle" {
            self.act = if self.focus { "focus" } else { "stand" }.to_string();
            self.act_until = self.t + 3.0;
        }
        if st == "wait" && self.state != "wait" {
            self.say = None;
        }
        self.state = st.to_string();
        self.detail = det.to_string();
    }

    pub fn say_text(&mut self, text: &str, dur: f64) {
        self.say = Some(text.to_string());
        self.say_until = self.t + dur;
    }

    pub fn greet(&mut self) {
        let h = local_hour();
        let msg = if (5..11).contains(&h) {
            lang::t("Good morning!", "Günaydın!")
        } else if h < 17 {
            lang::t("Hi!", "Selam!")
        } else if h < 22 {
            lang::t("Good evening!", "İyi akşamlar!")
        } else {
            lang::t("Night owl, huh?", "Gece kuşu musun?")
        };
        self.say_text(msg, 4.0);
        self.force_act("wave", 2.5);
    }

    pub fn force_act(&mut self, act: &str, dur: f64) {
        self.act = act.to_string();
        self.act_start = self.t;
        self.act_until = self.t + dur;
        if act == "butterfly" {
            self.bf_dir = if self.mx > ((self.lo() + self.hi()) / 2.0) as f64 {
                -1.0
            } else {
                1.0
            };
            self.bf_x = if self.bf_dir > 0.0 {
                self.mx as f32 + 60.0
            } else {
                self.mx as f32 - 20.0
            };
            self.bf_y = 12.0;
            self.bf_phase = 0.0;
        } else if act == "bubbles" {
            self.bubbles_left = 3 + self.rnd.next_max(3) as u8;
            self.next_bubble = self.t + 0.25;
        } else if act == "star" {
            let max_x = (self.width - self.panel() - 125).max(16) as f32;
            self.star_x = ((self.mx as f32) - 25.0).clamp(16.0, max_x);
        }
    }

    pub fn walk_to(&mut self, x: f32) {
        if self.focus || (self.state != "idle" && self.state != "sleep") {
            return;
        }
        if self.state == "sleep" {
            self.state = "idle".to_string();
            self.yawn_to_sleep = false;
            self.say_text(lang::t("Huh? I'm up!", "Hı? Uyandım!"), 2.0);
        }
        self.tx = clamp_f32(x as f64 - (SW as f64) / 2.0, self.lo() as f64, self.hi() as f64) as f64;
        self.force_act("walk", 10.0);
    }

    pub fn pet(&mut self) {
        self.pet_at = self.t;
        for i in 0..3 {
            let vx = (self.rnd.next_double() * 20.0 - 10.0) as f32;
            self.parts.push(Particle {
                x: self.mx as f32 + 20.0 + (i * 6) as f32,
                y: (self.height - 30) as f32,
                vx,
                vy: -18.0 - (i * 6) as f32,
                life: 1.6,
                max: 1.6,
                size: 8.0,
                c: Rgb::new(240, 90, 120),
                kind: PartKind::Char("♥"),
                fall: false,
                wobble: 0.0,
            });
        }
        let lines = pet_lines();
        let idx = self.rnd.next_max(lines.len());
        self.say_text(lines[idx], 2.0);
    }

    pub fn confetti(&mut self) {
        if self.focus {
            return;
        }
        for _ in 0..26 {
            let dx = (self.rnd.next_double() * 30.0 - 15.0) as f32;
            let vx = (self.rnd.next_double() * 120.0 - 60.0) as f32;
            let vy = (-self.rnd.next_double() * 70.0 - 40.0) as f32;
            let c = CONF[self.rnd.next_max(CONF.len())];
            let sz = (2 + self.rnd.next_max(2)) as f32;
            self.parts.push(Particle {
                x: self.mx as f32 + (SW as f32) / 2.0 + dx,
                y: (self.height - 26) as f32,
                vx,
                vy,
                life: 2.2,
                max: 2.2,
                size: sz,
                c,
                kind: PartKind::Rect,
                fall: true,
                wobble: 0.0,
            });
        }
    }

    pub fn drop_badge(&mut self, card: usize, row: usize, amount: i32) {
        if self.focus {
            return;
        }
        self.drops.retain(|d| !(d.card == card && d.row == row));
        self.drops.push(DropBadge {
            card,
            row,
            amount,
            at: self.t,
        });
        if card > 0 {
            self.show_extra(25.0);
        }
        if amount >= 2 && self.state == "idle" && self.say.is_none() {
            let msg = format!("Nom! {} −{}", NAMES[card], lang::pct(amount));
            self.say_text(&msg, 3.0);
        }
    }

    fn move_to(&mut self, step: f64) {
        let d = self.tx - self.mx;
        if d.abs() > 0.5 {
            self.dir = if d > 0.0 { 1.0 } else { -1.0 };
        }
        if d.abs() <= step {
            self.mx = self.tx;
        } else {
            self.mx += (if d > 0.0 { 1.0 } else { -1.0 }) * step;
        }
    }

    fn pick_act(&mut self) {
        const ACTS: [&str; 14] = [
            "walk", "walk", "walk", "stand", "stand", "tea", "tea", "book", "wave", "stretch",
            "butterfly", "look", "yawn", "bubbles",
        ];
        let mut a = if self.night() && self.rnd.next_max(10) == 0 {
            "star"
        } else {
            ACTS[self.rnd.next_max(ACTS.len())]
        };
        if a == "wave" && !self.has_mouse {
            a = "stand";
        }
        let dur = match a {
            "walk" => 12.0,
            "tea" | "book" => 9.0 + self.rnd.next_double() * 6.0,
            "butterfly" => 14.0,
            "wave" | "stretch" => 2.5,
            "yawn" => 1.5,
            "bubbles" => 4.0,
            "star" => 2.4,
            _ => 4.0 + self.rnd.next_double() * 5.0,
        };
        self.force_act(a, dur);
        if a == "walk" {
            let lo = self.lo() as f64;
            let hi = self.hi() as f64;
            self.tx = lo + self.rnd.next_double() * (hi - lo);
        }
        if a == "stretch" {
            self.say_text("Ahh~", 1.8);
        }
    }

    pub fn step(&mut self, dt: f64) {
        self.t += dt;
        let dtf = dt as f32;
        let mut popped: Vec<(f32, f32, f32)> = Vec::new();
        let mut i = self.parts.len();
        while i > 0 {
            i -= 1;
            let p = &mut self.parts[i];
            p.life -= dtf;
            match p.kind {
                PartKind::Bubble => {
                    p.wobble += dtf * 4.5;
                    p.x += (p.vx + p.wobble.sin() * 6.0) * dtf;
                    p.y += p.vy * dtf;
                    if p.life <= 0.0 {
                        popped.push((p.x, p.y, p.size));
                        self.parts.remove(i);
                    }
                }
                PartKind::Pop => {
                    if p.life <= 0.0 {
                        self.parts.remove(i);
                    }
                }
                PartKind::Rect | PartKind::Char(_) => {
                    if p.fall {
                        p.vy += 160.0 * dtf;
                    } else {
                        p.vx *= 0.97;
                    }
                    p.x += p.vx * dtf;
                    p.y += p.vy * dtf;
                    if p.life <= 0.0 {
                        self.parts.remove(i);
                    }
                }
            }
        }
        for (px, py, psz) in popped {
            self.parts.push(Particle {
                x: px,
                y: py,
                vx: 0.0,
                vy: 0.0,
                life: 0.24,
                max: 0.24,
                size: psz,
                c: Rgb::new(225, 242, 255),
                kind: PartKind::Pop,
                fall: false,
                wobble: 0.0,
            });
        }
        if self.say.is_some() && self.t > self.say_until {
            self.say = None;
        }
        let target = if (self.extra.is_some() || self.codex.is_some()) && self.t < self.extra_until {
            1.0f32
        } else {
            0.0f32
        };
        if target > self.vis {
            self.vis = (self.vis + dtf / 0.35).min(1.0);
        } else if target < self.vis {
            self.vis = (self.vis - dtf / 0.35).max(0.0);
        }
        let hi = self.hi() as f64;
        if self.mx > hi {
            self.mx = hi.max(self.mx - 160.0 * dt);
            self.dir = -1.0;
        }
        if self.tx > hi {
            self.tx = hi;
        }

        if !self.focus
            && self.has_mouse
            && !self.was_near
            && self.t - self.away_since > 25.0
            && self.state == "idle"
            && self.act != "walk"
        {
            self.force_act("wave", 2.2);
            self.say_text(lang::t("Hi!", "Selam!"), 2.0);
        }
        if !self.has_mouse && self.was_near {
            self.away_since = self.t;
        }
        self.was_near = self.has_mouse;

        match self.state.as_str() {
            "tool" => {
                if self.focus {
                    self.act = "focus".to_string();
                } else {
                    if (self.tx - self.mx).abs() < 2.0 {
                        let lo = self.lo() as f64;
                        let hi = self.hi() as f64;
                        self.tx = lo + self.rnd.next_double() * (hi - lo);
                    }
                    self.move_to(75.0 * dt);
                    self.act = "run".to_string();
                }
            }
            "think" => {
                self.act = "think".to_string();
            }
            "wait" => {
                self.act = "wait".to_string();
            }
            "done" => {
                self.act = if self.focus { "focus" } else { "cheer" }.to_string();
            }
            "sleep" => {
                if self.focus {
                    self.act = "focus".to_string();
                } else if self.yawn_to_sleep {
                    if self.t >= self.act_until {
                        self.yawn_to_sleep = false;
                        self.act = "sleep".to_string();
                    } else {
                        self.act = "yawn".to_string();
                    }
                } else {
                    self.act = "sleep".to_string();
                }
            }
            _ => {
                if self.focus {
                    self.act = "focus".to_string();
                    return;
                }
                if matches!(
                    self.act.as_str(),
                    "run" | "think" | "wait" | "cheer" | "sleep" | "focus"
                ) {
                    self.act = "stand".to_string();
                    self.act_until = self.t + 2.0;
                }
                if self.t > self.act_until {
                    self.pick_act();
                }
                if self.act == "walk" {
                    self.move_to(30.0 * dt);
                    if (self.tx - self.mx).abs() < 0.5 {
                        self.act = "stand".to_string();
                        self.act_until = self.t + 2.0 + self.rnd.next_double() * 3.0;
                    }
                } else if self.act == "butterfly" {
                    self.bf_phase += dt;
                    self.bf_x += self.bf_dir * 24.0 * dtf;
                    self.bf_y = 11.0 + ((self.bf_phase * 3.1).sin() as f32) * 6.0;
                    self.tx = clamp_f32(
                        (self.bf_x - self.bf_dir * 30.0 - (SW as f32) / 2.0) as f64,
                        self.lo() as f64,
                        self.hi() as f64,
                    ) as f64;
                    self.move_to(27.0 * dt);
                    if self.bf_x < -10.0 || self.bf_x > (self.width - self.panel()) as f32 {
                        self.act_until = self.t;
                    }
                } else if self.act == "bubbles"
                    && self.bubbles_left > 0
                    && self.t >= self.next_bubble
                {
                    let life = (1.0 + self.rnd.next_double() * 1.5) as f32;
                    let sz = (4 + self.rnd.next_max(3)) as f32;
                    let vx = (12.0 + self.rnd.next_double() * 14.0) as f32;
                    let vy = -(7.0 + self.rnd.next_double() * 7.0) as f32;
                    let wob = (self.rnd.next_double() * 6.28) as f32;
                    self.parts.push(Particle {
                        x: self.mx as f32 + 13.5 * (S as f32),
                        y: (self.height - 7 * S - 5) as f32 + 5.0,
                        vx,
                        vy,
                        life,
                        max: life,
                        size: sz,
                        c: Rgb::new(195, 232, 255),
                        kind: PartKind::Bubble,
                        fall: false,
                        wobble: wob,
                    });
                    self.bubbles_left -= 1;
                    self.next_bubble = self.t + 0.45 + self.rnd.next_double() * 0.35;
                }
                if self.t > self.next_say
                    && self.say.is_none()
                    && !matches!(self.act.as_str(), "stretch" | "yawn" | "star")
                {
                    let use_full = self.pet_quota().is_some_and(|q| q.su == 0 && q.wu<100)
                        && self.rnd.next_max(2) == 0;
                    let line = if use_full {
                        let ls = full_lines();
                        ls[self.rnd.next_max(ls.len())]
                    } else {
                        let ls = idle_lines();
                        ls[self.rnd.next_max(ls.len())]
                    };
                    self.say_text(line, 3.5);
                    self.next_say = self.t + 50.0 + self.rnd.next_double() * 70.0;
                }
            }
        }
    }
}
