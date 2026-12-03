// Perch: a little Claude that lives on the empty part of the taskbar.
// It thinks, runs around while tools work, jumps when it needs you, sleeps when idle,
// keeps itself busy (tea, books, butterflies) and shows the Claude quota on the right.
// Claude Code hooks call "Perch.exe --hook" to tell it what is going on.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

static class N
{
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string n);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    public delegate void WinEvent(IntPtr hook, uint ev, IntPtr h, int obj, int child, uint thread, uint time);
    [DllImport("user32.dll")] public static extern IntPtr SetWinEventHook(uint min, uint max, IntPtr mod, WinEvent cb, uint pid, uint tid, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("kernel32.dll")] public static extern bool SetProcessWorkingSetSize(IntPtr p, IntPtr min, IntPtr max);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint f);
    [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rt, B; }
}

// Runs the quota readers on a separate, invisible desktop. claude/agy (or their updaters)
// sometimes open console windows; on that desktop nothing can reach the user's screen.
static class Hidden
{
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateDesktop(string name, IntPtr dev, IntPtr mode, int flags, uint access, IntPtr sa);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcess(string app, StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string cwd, ref SI si, out PI pi);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateFile(string n, uint access, uint share, ref SA sa, uint disp, uint flags, IntPtr t);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr h, uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SI { public int cb; public string Reserved, Desktop, Title; public int X, Y, XSize, YSize, XChars, YChars, Fill, Flags; public short Show, R2; public IntPtr R3, In, Out, Err; }
    [StructLayout(LayoutKind.Sequential)] struct PI { public IntPtr Process, Thread; public int Pid, Tid; }
    [StructLayout(LayoutKind.Sequential)] struct SA { public int Length; public IntPtr Sd; public bool Inherit; }
    const string Desk = "PerchProbe";
    static string py;
    // A real python.exe from PATH that has pywinpty. The Microsoft Store alias (WindowsApps) cannot start on another desktop (0xc0000142).
    public static string Py
    {
        get
        {
            if (py != null) return py;
            foreach (var d in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';'))
                try { string f = Path.Combine(d.Trim(), "python.exe"); if (d.Trim() != "" && d.IndexOf("WindowsApps", StringComparison.OrdinalIgnoreCase) < 0 && File.Exists(f) && Directory.Exists(Path.Combine(d.Trim(), @"Lib\site-packages\winpty"))) return py = "\"" + f + "\""; } catch { }
            return py = "python"; // Store python only: run it on the normal desktop (still windowless)
        }
    }
    static IntPtr desk;

    public static void Run(string cmd, string cwd, string outFile, int timeoutMs)
    {
        if (desk == IntPtr.Zero) desk = CreateDesktop(Desk, IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero); // kept open while Perch runs
        var si = new SI { cb = Marshal.SizeOf(typeof(SI)), Desktop = desk != IntPtr.Zero && Py != "python" ? Desk : null, Flags = 0x1, Show = 0 }; // SW_HIDE
        IntPtr fh = IntPtr.Zero;
        if (outFile != null)
        {
            var sa = new SA { Length = Marshal.SizeOf(typeof(SA)), Inherit = true };
            fh = CreateFile(outFile, 0x40000000, 1, ref sa, 2, 0x80, IntPtr.Zero); // write, CREATE_ALWAYS
            if (fh != new IntPtr(-1)) { si.Flags |= 0x100; si.Out = fh; si.Err = fh; } else fh = IntPtr.Zero;
        }
        PI pi;
        bool ok = CreateProcess(null, new StringBuilder(cmd), IntPtr.Zero, IntPtr.Zero, fh != IntPtr.Zero, 0x08000000, IntPtr.Zero, cwd, ref si, out pi); // CREATE_NO_WINDOW
        if (fh != IntPtr.Zero) CloseHandle(fh);
        if (!ok) return;
        if (WaitForSingleObject(pi.Process, (uint)timeoutMs) != 0) TerminateProcess(pi.Process, 1);
        CloseHandle(pi.Process); CloseHandle(pi.Thread);
    }
}

// UI language: US English by default, Turkish as an option (right-click menu or --lang tr)
static class L
{
    public static bool Tr;
    public static string T(string en, string tr) { return Tr ? tr : en; }
    public static string Pct(int n) { return Tr ? "%" + n : n + "%"; }
    static readonly string[] En = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".Split(' '), Ay = "Oca Şub Mar Nis May Haz Tem Ağu Eyl Eki Kas Ara".Split(' ');
    public static string Months(string s) { if (Tr) for (int i = 0; i < 12; i++) s = s.Replace(En[i], Ay[i]); return s; }
    const string Key = @"Software\Perch";
    public static bool Load()
    {
        bool old = Tr;
        try { using (var k = Registry.CurrentUser.OpenSubKey(Key)) Tr = k != null && (k.GetValue("Lang") as string) == "tr"; } catch { }
        return old != Tr;
    }
    public static void Save(bool tr) { using (var k = Registry.CurrentUser.CreateSubKey(Key)) k.SetValue("Lang", tr ? "tr" : "en"); Tr = tr; }
}

static class Program
{
    public static readonly string Dir = AppDomain.CurrentDomain.BaseDirectory;
    public static readonly string StateDir = Path.Combine(Dir, "state");

    [STAThread]
    static int Main(string[] a)
    {
        if (a.Length > 0 && a[0] == "--hook") return Hook();
        if (a.Length > 1 && a[0] == "--lang") { L.Save(a[1] == "tr"); return 0; }
        L.Load();
        N.SetProcessDPIAware();
        if (a.Length > 0 && a[0] == "--quick") { Perch.QuickRead(); return 0; } // test hook: hover refresh path
        if (a.Length > 1 && a[0] == "--shot") { L.Tr = a.Length > 2 && a[2] == "tr"; Shots.Render(a[1]); return 0; }
        bool fresh;
        using (var m = new Mutex(true, "PerchTaskbarClaude", out fresh))
        {
            if (!fresh) return 0;
            Application.EnableVisualStyles();
            Application.Run(new Perch());
        }
        return 0;
    }

    static string J(string s, string key)
    {
        var m = Regex.Match(s, "\"" + key + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
        return m.Success ? m.Groups[1].Value : "";
    }

    // Hook mode: read the event JSON from stdin, write state/<session>.txt
    static int Hook()
    {
        try
        {
            if (Environment.GetEnvironmentVariable("PERCH_PROBE") == "1") return 0;
            string s = Console.In.ReadToEnd();
            string ev = J(s, "hook_event_name"), sid = Regex.Replace(J(s, "session_id"), "[^A-Za-z0-9_-]", "");
            if (sid == "") return 0;
            Directory.CreateDirectory(StateDir);
            string f = Path.Combine(StateDir, sid + ".txt"), st = null, det = "";
            switch (ev)
            {
                case "UserPromptSubmit": case "PostToolUse": st = "think"; break;
                case "PreToolUse": st = "tool"; det = J(s, "tool_name"); break;
                case "PermissionRequest": st = "wait"; break;
                case "Notification": if (J(s, "message").ToLower().Contains("permission")) st = "wait"; break;
                case "Stop": st = "done"; break;
                case "SessionEnd": if (File.Exists(f)) File.Delete(f); return 0;
            }
            if (st != null) File.WriteAllText(f, st + "|" + det + "|" + DateTimeOffset.UtcNow.ToUnixTimeSeconds());
        }
        catch { }
        return 0;
    }
}

// ---------------- the window: placement, hooks, quota refresh ----------------
class Perch : Form
{
    const int W = 920;
    readonly System.Windows.Forms.Timer anim = new System.Windows.Forms.Timer(), slow = new System.Windows.Forms.Timer();
    readonly ToolTip tip = new ToolTip();
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly Scene sc = new Scene(W, Environment.TickCount);
    Color bg = Color.FromArgb(32, 32, 32);
    double lastTick, doneAt = -99;
    bool refreshing, extraRefreshing, quickRunning, wasOverCards;
    DateTime lastQuick = DateTime.MinValue;
    static readonly object fileLock = new object();
    DateTime lastQuota = DateTime.MinValue, lastExtra = DateTime.MinValue, claudeUsed = DateTime.MinValue, otherUsed = DateTime.MinValue, lastProcScan = DateTime.MinValue;
    bool wasCalm;
    // drop the working set (what Task Manager shows); pages Perch touches again come back on demand
    static void Trim() { GC.Collect(); GC.WaitForPendingFinalizers(); N.SetProcessWorkingSetSize(Process.GetCurrentProcess().Handle, (IntPtr)(-1), (IntPtr)(-1)); }
    static bool Running(params string[] names) { foreach (var n in names) { var ps = Process.GetProcessesByName(n); bool any = ps.Length > 0; foreach (var p in ps) p.Dispose(); if (any) return true; } return false; }
    static readonly string Gauge = Path.GetFullPath(Path.Combine(Program.Dir, "..", "Gauge", "gauge.py"));

    public Perch()
    {
        FormBorderStyle = FormBorderStyle.None; ShowInTaskbar = false; TopMost = true; DoubleBuffered = true;
        StartPosition = FormStartPosition.Manual; Size = new Size(W, 40); Text = "Perch"; BackColor = TransparencyKey = bg;
        BuildMenu();
        sc.Q = Quota.Load(); sc.Extra = Quota.LoadExtras();
        anim.Interval = 40; anim.Tick += (s, e) => Frame();
        slow.Interval = 500; slow.Tick += (s, e) => Watch();
        anim.Start(); slow.Start();
        Place(); ReadStates(); RefreshQuota(); RefreshExtras(); UpdateTip();
        sc.Greet(); sc.ShowExtra(0, 8); sc.ShowExtra(1, 8);
    }

    void BuildMenu()
    {
        var menu = new ContextMenuStrip();
        menu.Items.Add(L.T("Refresh quotas", "Kotaları yenile"), null, (s, e) => { RefreshQuota(); RefreshExtras(); });
        menu.Items.Add(L.T("Tea break", "Çay molası ver"), null, (s, e) => sc.ForceAct("tea", 12));
        var auto = new ToolStripMenuItem(L.T("Start with Windows", "Windows açılınca başlat")) { Checked = AutoStart };
        auto.Click += (s, e) => { AutoStart = !AutoStart; auto.Checked = AutoStart; };
        menu.Items.Add(auto);
        var lang = new ToolStripMenuItem(L.T("Language", "Dil"));
        lang.DropDownItems.Add(new ToolStripMenuItem("English", null, (s, e) => SetLang(false)) { Checked = !L.Tr });
        lang.DropDownItems.Add(new ToolStripMenuItem("Türkçe", null, (s, e) => SetLang(true)) { Checked = L.Tr });
        menu.Items.Add(lang);
        menu.Items.Add(L.T("Quit", "Çıkış"), null, (s, e) => Close());
        var old = ContextMenuStrip; ContextMenuStrip = menu;
        if (old != null) BeginInvoke((Action)(() => old.Dispose()));
    }

    void SetLang(bool tr) { L.Save(tr); BeginInvoke((Action)(() => { BuildMenu(); UpdateTip(); })); }

    protected override CreateParams CreateParams
    {
        get { var c = base.CreateParams; c.ExStyle |= 0x80 | 0x08000000 | 0x8; return c; } // toolwindow, noactivate, topmost
    }
    protected override bool ShowWithoutActivation { get { return true; } }

    static bool AutoStart
    {
        get { using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run")) return k != null && k.GetValue("Perch") != null; }
        set
        {
            using (var k = Registry.CurrentUser.CreateSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run"))
                if (value) k.SetValue("Perch", "\"" + Application.ExecutablePath + "\""); else k.DeleteValue("Perch", false);
        }
    }

    void Frame()
    {
        double t = clock.Elapsed.TotalSeconds, dt = Math.Min(0.1, t - lastTick);
        lastTick = t;
        var c = Cursor.Position; float lx = c.X - Left, ly = c.Y - Top;
        sc.HasMouse = ly > -170 && ly < Height + 5 && lx > -120 && lx < Width + 40;
        sc.MouseX = lx; sc.MouseY = ly;
        sc.Hover = sc.MascotRect.Contains((int)lx, (int)ly);
        // hovering the quota cards shows all of them; only the instant source (DeepSeek, local DB) refreshes
        bool overCards = lx >= Width - sc.Panel && lx < Width && ly >= 0 && ly < Height;
        if (overCards) { sc.ShowExtra(0, 1.2); sc.ShowExtra(1, 1.2); if (!wasOverCards) QuickExtras(); }
        wasOverCards = overCards;
        sc.Step(dt);
        anim.Interval = sc.Calm ? 110 : 40;
        if (sc.Calm && !wasCalm) Trim(); // fell asleep: hand idle pages back to Windows
        wasCalm = sc.Calm;
        Invalidate();
    }

    // right side of the empty taskbar, just left of the tray
    Rectangle Spot()
    {
        IntPtr tb = N.FindWindow("Shell_TrayWnd", null);
        N.R t, n;
        if (tb == IntPtr.Zero || !N.GetWindowRect(tb, out t)) return Rectangle.Empty;
        IntPtr tray = N.FindWindowEx(tb, IntPtr.Zero, "TrayNotifyWnd", null);
        int right = tray != IntPtr.Zero && N.GetWindowRect(tray, out n) ? n.L : t.Rt - 300;
        if (t.B - t.T > t.Rt - t.L) return Rectangle.Empty; // vertical taskbar: skip
        if (t.T >= Screen.PrimaryScreen.Bounds.Bottom - 4) return Rectangle.Empty; // auto-hidden taskbar
        return new Rectangle(right - W - 8, t.T, W, t.B - t.T);
    }

    void Place()
    {
        var r = Spot();
        if (r.IsEmpty) return;
        if (r.Height != Height || Left != r.X || Top != r.Y)
        {
            try
            {
                using (var b = new Bitmap(1, 1))
                using (var g = Graphics.FromImage(b)) { g.CopyFromScreen(r.X - 4, r.Y + r.Height / 2, 0, 0, new Size(1, 1)); bg = b.GetPixel(0, 0); }
                // the background is a color key: those pixels are see-through and click-through, so the real
                // (translucent) taskbar shows behind Claude instead of a flat box
                BackColor = TransparencyKey = bg;
            }
            catch { }
            Bounds = r; sc.Height = r.Height;
        }
    }

    static bool FullscreenApp()
    {
        IntPtr fg = N.GetForegroundWindow();
        if (fg == IntPtr.Zero) return false;
        var sb = new StringBuilder(64); N.GetClassName(fg, sb, 64);
        string c = sb.ToString();
        if (c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd") return false;
        N.R r; if (!N.GetWindowRect(fg, out r)) return false;
        var s = Screen.PrimaryScreen.Bounds;
        return r.L <= s.Left && r.T <= s.Top && r.Rt >= s.Right && r.B >= s.Bottom;
    }

    // hovering a taskbar button raises the taskbar over Perch; win back the top as soon as the z-order changes
    N.WinEvent reorder;
    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        reorder = (hk, ev, h, o, c, th, tm) => { if (Visible && BelowTaskbar()) N.SetWindowPos(Handle, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); };
        N.SetWinEventHook(0x8004, 0x8004, IntPtr.Zero, reorder, 0, 0, 0); // EVENT_OBJECT_REORDER, out of context
    }

    bool BelowTaskbar()
    {
        IntPtr tb = N.FindWindow("Shell_TrayWnd", null);
        for (IntPtr h = N.GetWindow(Handle, 3); h != IntPtr.Zero; h = N.GetWindow(h, 3)) if (h == tb) return true; // GW_HWNDPREV: windows above us
        return false;
    }

    void Watch()
    {
        if (L.Load()) { BuildMenu(); UpdateTip(); }
        if (FullscreenApp() || Spot().IsEmpty) { if (Visible) { Hide(); anim.Stop(); Trim(); } }
        else
        {
            if (!Visible) { Show(); anim.Start(); }
            Place();
            N.SetWindowPos(Handle, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); // keep above the taskbar
        }
        ReadStates();
        // read quotas only when they can have changed: each read starts claude.exe (~300 MB for ~4 s) or agy (~26 s)
        var now = DateTime.Now;
        if (sc.State == "think" || sc.State == "tool" || sc.State == "wait" || sc.State == "done") claudeUsed = now;
        if ((now - lastProcScan).TotalSeconds >= 5)
        {
            lastProcScan = now;
            if (!extraRefreshing && !quickRunning && Running("agy", "Antigravity", "opencode")) otherUsed = now;
        }
        var age = (now - lastQuota).TotalMinutes;
        if (sc.Q == null ? age > 5 : (claudeUsed > lastQuota && age > 5) || (sc.State == "done" && age > 1.5) || (sc.Q.ResetSince() && age > 2) || age > 60) RefreshQuota();
        var eage = (now - lastExtra).TotalMinutes;
        bool extraReset = (sc.Extra[0] != null && sc.Extra[0].ResetSince()) || (sc.Extra[1] != null && sc.Extra[1].ResetSince());
        if ((otherUsed > lastExtra && eage > 10) || (extraReset && eage > 2) || eage > 60) RefreshExtras();
    }

    // what is Claude doing? read state/*.txt written by the hooks
    void ReadStates()
    {
        string best = null, bestDet = ""; double newest = 0; int working = 0;
        long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        if (Directory.Exists(Program.StateDir))
            foreach (var f in Directory.GetFiles(Program.StateDir, "*.txt"))
            {
                string[] p;
                try { p = File.ReadAllText(f).Split('|'); } catch { continue; }
                if (p.Length < 3) continue;
                long at; long.TryParse(p[2], out at);
                long age = now - at;
                if (age > 86400) { try { File.Delete(f); } catch { } continue; }
                bool live = (p[0] == "think" || p[0] == "tool" || p[0] == "wait") && age < 900;
                if (live) working++;
                int rank = !live ? 0 : p[0] == "wait" ? 3 : p[0] == "tool" ? 2 : 1;
                int bestRank = best == null ? -1 : best == "wait" ? 3 : best == "tool" ? 2 : best == "think" ? 1 : 0;
                if (rank > bestRank || (rank == bestRank && at > newest)) { best = live ? p[0] : "rest"; bestDet = p[1]; }
                newest = Math.Max(newest, at);
            }
        double since = now - newest, t = clock.Elapsed.TotalSeconds;
        string next = best != null && best != "rest" ? best : since < 5 ? "done" : since < 180 ? "idle" : "sleep";
        if (newest == 0) next = "sleep";
        if (next == "done" && sc.State != "done") doneAt = t;
        if (sc.State == "done" && t - doneAt < 3.5 && (next == "idle" || next == "done")) next = "done";
        sc.Busy = working;
        sc.SetState(next, bestDet);
    }

    void RefreshQuota()
    {
        if (refreshing) return;
        refreshing = true; sc.Refreshing = true; lastQuota = DateTime.Now;
        var th = new Thread(() =>
        {
            try
            {
                Hidden.Run(Hidden.Py + " \"" + Path.Combine(Program.Dir, "usage.py") + "\"", Program.Dir, null, 60000);
            }
            catch { }
            try
            {
                BeginInvoke((Action)(() =>
                {
                    var old = sc.Q; var nq = Quota.Load();
                    if (nq != null)
                    {
                        if (old != null && nq.SU + 30 < old.SU) { sc.Confetti(); sc.Say(L.T("Quota reset!", "Kota yenilendi!"), 4); }
                        else if (old != null && nq.SU >= 90 && old.SU < 90) sc.Say(L.T("Quota running low, go easy!", "Kota azaldı, idareli!"), 4);
                        else Compare(0, old, nq);
                        sc.Q = nq;
                    }
                    refreshing = false; sc.Refreshing = false; UpdateTip();
                }));
            }
            catch { }
        }) { IsBackground = true };
        th.Start();
    }

    void Compare(int card, Quota old, Quota nq)
    {
        if (old == null || nq == null) return;
        if (old.SU >= 0 && nq.SU >= 0 && nq.SU != old.SU) sc.Drop_(card, 0, nq.SU - old.SU);
        if (old.WU >= 0 && nq.WU >= 0 && nq.WU != old.WU) sc.Drop_(card, 1, nq.WU - old.WU);
    }

    // DeepSeek only (gauge.py --go reads a local DB, ~1.5 s); at most every 30 s
    void QuickExtras()
    {
        if (quickRunning || extraRefreshing || !File.Exists(Gauge) || (DateTime.Now - lastQuick).TotalSeconds < 30) return;
        quickRunning = true; lastQuick = DateTime.Now;
        new Thread(() =>
        {
            QuickRead();
            try
            {
                BeginInvoke((Action)(() =>
                {
                    var nx = Quota.LoadExtras();
                    Compare(2, sc.Extra[1], nx[1]); if (nx[1] != null) sc.Extra[1] = nx[1];
                    quickRunning = false; UpdateTip();
                }));
            }
            catch { }
        }) { IsBackground = true }.Start();
    }

    public static void QuickRead()
    {
        try
        {
            string tmp = Path.Combine(Program.Dir, "go.tmp");
            Hidden.Run(Hidden.Py + " \"" + Gauge + "\" --go", Path.GetDirectoryName(Gauge), tmp, 15000);
            string o = File.Exists(tmp) ? File.ReadAllText(tmp, Encoding.UTF8) : "";
            if (o.TrimStart().StartsWith("{")) lock (fileLock) File.WriteAllText(Path.Combine(Program.Dir, "extras.json"), KeepGood(o));
        }
        catch { }
    }

    void RefreshExtras()
    {
        if (extraRefreshing || !File.Exists(Gauge)) return;
        extraRefreshing = true; sc.ExtraRefreshing = true; lastExtra = DateTime.Now;
        new Thread(() =>
        {
            try
            {
                string tmp = Path.Combine(Program.Dir, "extras.tmp");
                Hidden.Run(Hidden.Py + " \"" + Gauge + "\" --json", Path.GetDirectoryName(Gauge), tmp, 90000);
                string o = File.Exists(tmp) ? File.ReadAllText(tmp, Encoding.UTF8) : "";
                if (o.TrimStart().StartsWith("{")) lock (fileLock) File.WriteAllText(Path.Combine(Program.Dir, "extras.json"), KeepGood(o));
            }
            catch { }
            try
            {
                BeginInvoke((Action)(() =>
                {
                    var nx = Quota.LoadExtras();
                    for (int i = 0; i < 2; i++) { Compare(i + 1, sc.Extra[i], nx[i]); if (nx[i] != null) sc.Extra[i] = nx[i]; }
                    extraRefreshing = false; sc.ExtraRefreshing = false; UpdateTip();
                }));
            }
            catch { }
        }) { IsBackground = true }.Start();
    }

    // if a provider failed this time (agy sometimes times out), keep its last good block
    static string KeepGood(string fresh)
    {
        try
        {
            var js = new System.Web.Script.Serialization.JavaScriptSerializer();
            string file = Path.Combine(Program.Dir, "extras.json");
            if (!File.Exists(file)) return fresh;
            var n = (Dictionary<string, object>)js.DeserializeObject(fresh);
            var o = (Dictionary<string, object>)js.DeserializeObject(File.ReadAllText(file));
            foreach (var k in new[] { "agy", "go" })
            {
                var nb = n.ContainsKey(k) ? n[k] as Dictionary<string, object> : null;
                if ((nb == null || !(nb["ok"] is bool) || !(bool)nb["ok"]) && o.ContainsKey(k)) n[k] = o[k];
            }
            return js.Serialize(n);
        }
        catch { return fresh; }
    }

    void UpdateTip()
    {
        var sb = new StringBuilder();
        string[] longName = { "Claude", "Gemini (Antigravity)", "DeepSeek (OpenCode Go)" };
        var all = new[] { sc.Q, sc.Extra[0], sc.Extra[1] };
        Func<int, string, string> row = (u, rs) => u < 0 ? "—" : L.Pct(100 - u) + L.T(" left", " kaldı") + (rs != "" ? " (" + L.Months(rs) + ")" : "");
        for (int i = 0; i < 3; i++)
        {
            var q = all[i];
            if (q == null) { if (i == 0) sb.AppendLine(L.T("Claude: quota could not be read", "Claude: kota okunamadı")); continue; }
            sb.AppendLine(longName[i] + "  ·  " + L.T("5 hours: ", "5 saat: ") + row(q.SU, q.SR) + "  ·  " + L.T("week: ", "hafta: ") + row(q.WU, q.WR));
        }
        sb.Append(L.T("Click Claude: pet it · Hover the quota: see all · Click it: refresh all",
                      "Claude'a tıkla: sev · Kotanın üstüne gel: hepsini gör · Tıkla: hepsini yenile"));
        tip.SetToolTip(this, sb.ToString());
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        if (e.Button != MouseButtons.Left) return;
        if (e.X > Width - sc.Panel) { RefreshQuota(); RefreshExtras(); sc.ShowExtra(0, 10); sc.ShowExtra(1, 10); }
        else if (sc.MascotRect.Contains(e.Location)) sc.Pet();
        else sc.WalkTo(e.X);
    }

    protected override void OnPaint(PaintEventArgs e) { sc.Draw(e.Graphics, bg); }
}

// ---------------- the scene: behaviour + drawing (also used by --shot) ----------------
class Particle { public float X, Y, VX, VY, Life, Max, Size; public Color C; public string Ch; public bool Fall = true; }

class Scene
{
    public const int S = 3, SW = 14 * S;
    // Claude's card always shows; Gemini/DeepSeek slide out only when their numbers change
    public int Panel { get { float n = 0; for (int i = 0; i < 2; i++) if (Extra[i] != null) n += Ease(vis[i]); return (int)(202 + n * 190); } }
    readonly double[] extraUntil = new double[2];
    readonly float[] vis = new float[2];
    static float Ease(float v) { return v * v * (3 - 2 * v); }
    public void ShowExtra(int i, double secs) { extraUntil[i] = Math.Max(extraUntil[i], T + secs); }
    static readonly Color Body = Color.FromArgb(217, 119, 87), Leg = Color.FromArgb(170, 88, 62), Eye = Color.FromArgb(28, 22, 20);
    static string[] Think { get { return L.Tr ? new[] { "Düşünüyor", "Kafa yoruyor", "Demleniyor", "Kurcalıyor", "Tasarlıyor", "Çözüyor", "Hesaplıyor", "Plan kuruyor" }
                                                : new[] { "Thinking", "Pondering", "Brewing", "Tinkering", "Designing", "Solving", "Computing", "Plotting" }; } }
    static string[] Idle { get { return L.Tr ? new[] { "Bugün ne yapıyoruz?", "Çay demledim", "Bir şey lazımsa buradayım", "Hmm…", "Kod yazalım mı?", "Biraz sıkıldım", "Mola iyidir", "Ekranın çok güzel", "Su içmeyi unutma" }
                                               : new[] { "What are we making today?", "I made tea", "I'm here if you need me", "Hmm…", "Shall we write some code?", "A little bored", "Breaks are good", "Nice screen", "Drink some water" }; } }
    static string[] Full { get { return L.Tr ? new[] { "Kota fulle, hadi iş yapalım!", "Depo dolu, ne yapıyoruz?", "Bütün kota bizim, başlayalım mı?" }
                                    : new[] { "Full tank, let's build!", "Quota's full, what are we making?", "All quota, no work? Let's go!" }; } }
    static string[] PetLines { get { return L.Tr ? new[] { "Hihi", "Mrr ♥", "Gıdıklanıyorum!", "Yine yap!", "♥" } : new[] { "Hehe", "Purr ♥", "That tickles!", "Again!", "♥" }; } }
    static readonly string Spin = "·✢✳✶✻✽✻✶✳✢";
    static readonly Color[] Conf = { Color.FromArgb(217, 119, 87), Color.FromArgb(250, 200, 70), Color.FromArgb(108, 191, 108), Color.FromArgb(110, 170, 240), Color.FromArgb(230, 120, 190) };

    public int Width, Height = 40;
    public string State = "sleep", Detail = "";
    public int Busy;
    public Quota Q;
    public Quota[] Extra = new Quota[2];
    public bool ExtraRefreshing;
    class Drop { public int Card, Row, Amount; public double At; }
    readonly List<Drop> drops = new List<Drop>();
    public bool Refreshing, HasMouse, Hover;
    public float MouseX, MouseY;
    public bool? NightOverride;
    public double T, Mx = 80, Tx = 80, Dir = 1;
    public string Act = "stand";
    double actStart, actUntil = 4, sayUntil, nextSay = 45, doneAt = -99, petAt = -99, awaySince = -99, bfPhase;
    bool wasNear; string say; float bfX, bfY, bfDir;
    readonly List<Particle> parts = new List<Particle>();
    readonly Random rnd;
    readonly PointF[] stars;

    public Scene(int w, int seed)
    {
        Width = w; rnd = new Random(seed);
        var sr = new Random(7); stars = new PointF[22];
        for (int i = 0; i < stars.Length; i++) stars[i] = new PointF((float)sr.NextDouble() * (w - 470), 2 + (float)sr.NextDouble() * 22);
    }

    float Lo { get { return 6; } }
    float Hi { get { return Width - Panel - SW - 20; } }
    bool Night { get { if (NightOverride.HasValue) return NightOverride.Value; int h = DateTime.Now.Hour; return h >= 21 || h < 6; } }
    public bool Calm { get { return State == "sleep" && parts.Count == 0 && say == null && vis[0] == 0 && vis[1] == 0; } }
    public Rectangle MascotRect { get { return new Rectangle((int)Mx - 2, Height - 32, SW + 4, 30); } }

    // ---- control ----
    public void SetState(string st, string det)
    {
        if (st == "done" && State != "done") { doneAt = T; Confetti(); }
        if ((st == "idle") && State != "idle") { Act = "stand"; actUntil = T + 3; }
        if (st == "wait" && State != "wait") say = null;
        State = st; Detail = det;
    }

    public void Say(string text, double dur = 3.5) { say = text; sayUntil = T + dur; }

    public void Greet()
    {
        int h = DateTime.Now.Hour;
        Say(h >= 5 && h < 11 ? L.T("Good morning!", "Günaydın!") : h < 17 ? L.T("Hi!", "Selam!") : h < 22 ? L.T("Good evening!", "İyi akşamlar!") : L.T("Night owl, huh?", "Gece kuşu musun?"), 4);
        ForceAct("wave", 2.5);
    }

    public void ForceAct(string act, double dur)
    {
        Act = act; actStart = T; actUntil = T + dur;
        if (act == "butterfly") { bfDir = Mx > (Lo + Hi) / 2 ? -1 : 1; bfX = bfDir > 0 ? (float)Mx + 60 : (float)Mx - 20; bfY = 12; bfPhase = 0; }
    }

    public void WalkTo(float x)
    {
        if (State != "idle" && State != "sleep") return;
        if (State == "sleep") { State = "idle"; Say(L.T("Huh? I'm up!", "Hı? Uyandım!"), 2); }
        Tx = Clamp(x - SW / 2f, Lo, Hi); ForceAct("walk", 10);
    }

    public void Pet()
    {
        petAt = T;
        for (int i = 0; i < 3; i++)
            parts.Add(new Particle { X = (float)Mx + 20 + i * 6, Y = Height - 30, VX = (float)(rnd.NextDouble() * 20 - 10), VY = -18 - i * 6, Life = 1.6f, Max = 1.6f, Ch = "♥", C = Color.FromArgb(240, 90, 120), Fall = false, Size = 8 });
        Say(PetLines[rnd.Next(PetLines.Length)], 2);
    }

    public void Confetti()
    {
        for (int i = 0; i < 26; i++)
            parts.Add(new Particle
            {
                X = (float)Mx + SW / 2f + (float)(rnd.NextDouble() * 30 - 15), Y = Height - 26,
                VX = (float)(rnd.NextDouble() * 120 - 60), VY = (float)(-rnd.NextDouble() * 70 - 40),
                Life = 2.2f, Max = 2.2f, C = Conf[rnd.Next(Conf.Length)], Size = 2 + rnd.Next(2)
            });
    }

    static float Clamp(double v, double a, double b) { return (float)Math.Max(a, Math.Min(b, v)); }

    void MoveTo(double step)
    {
        double d = Tx - Mx;
        if (Math.Abs(d) > 0.5) Dir = Math.Sign(d);
        Mx = Math.Abs(d) <= step ? Tx : Mx + Math.Sign(d) * step;
    }

    void PickAct()
    {
        string[] acts = { "walk", "walk", "walk", "stand", "stand", "tea", "tea", "book", "wave", "stretch", "butterfly", "look" };
        string a = acts[rnd.Next(acts.Length)];
        if (a == "wave" && !HasMouse) a = "stand";
        ForceAct(a, a == "walk" ? 12 : a == "tea" || a == "book" ? 9 + rnd.NextDouble() * 6 : a == "butterfly" ? 14 : a == "wave" || a == "stretch" ? 2.5 : 4 + rnd.NextDouble() * 5);
        if (a == "walk") Tx = Lo + rnd.NextDouble() * (Hi - Lo);
        if (a == "stretch") Say("Ahh~", 1.8);
    }

    // ---- behaviour ----
    public void Step(double dt)
    {
        T += dt;
        for (int i = parts.Count - 1; i >= 0; i--)
        {
            var p = parts[i];
            p.Life -= (float)dt;
            if (p.Fall) p.VY += 160 * (float)dt; else p.VX *= 0.97f;
            p.X += p.VX * (float)dt; p.Y += p.VY * (float)dt;
            if (p.Life <= 0) parts.RemoveAt(i);
        }
        if (say != null && T > sayUntil) say = null;
        for (int i = 0; i < 2; i++)
        {
            float target = Extra[i] != null && T < extraUntil[i] ? 1 : 0;
            if (target > vis[i]) vis[i] = Math.Min(1, vis[i] + (float)dt / 0.35f);
            else if (target < vis[i]) vis[i] = Math.Max(0, vis[i] - (float)dt / 0.35f);
        }
        if (Mx > Hi) { Mx = Math.Max(Hi, Mx - 160 * dt); Dir = -1; } // a card slid over: step aside
        if (Tx > Hi) Tx = Hi;

        if (HasMouse && !wasNear && T - awaySince > 25 && State == "idle" && Act != "walk") { ForceAct("wave", 2.2); Say(L.T("Hi!", "Selam!"), 2); }
        if (!HasMouse && wasNear) awaySince = T;
        wasNear = HasMouse;

        switch (State)
        {
            case "tool":
                if (Math.Abs(Tx - Mx) < 2) Tx = Lo + rnd.NextDouble() * (Hi - Lo);
                MoveTo(75 * dt); Act = "run"; break;
            case "think": Act = "think"; break;
            case "wait": Act = "wait"; break;
            case "done": Act = "cheer"; break;
            case "sleep": Act = "sleep"; break;
            default:
                if (Act == "run" || Act == "think" || Act == "wait" || Act == "cheer" || Act == "sleep") { Act = "stand"; actUntil = T + 2; }
                if (T > actUntil) PickAct();
                if (Act == "walk") { MoveTo(30 * dt); if (Math.Abs(Tx - Mx) < 0.5) { Act = "stand"; actUntil = T + 2 + rnd.NextDouble() * 3; } }
                else if (Act == "butterfly")
                {
                    bfPhase += dt;
                    bfX += bfDir * 24 * (float)dt;
                    bfY = 11 + (float)Math.Sin(bfPhase * 3.1) * 6;
                    Tx = Clamp(bfX - bfDir * 30 - SW / 2f, Lo, Hi); MoveTo(27 * dt);
                    if (bfX < -10 || bfX > Width - Panel) actUntil = T;
                }
                if (T > nextSay && say == null && Act != "stretch") { Say(Q != null && Q.SU == 0 && rnd.Next(2) == 0 ? Full[rnd.Next(Full.Length)] : Idle[rnd.Next(Idle.Length)], 3.5); nextSay = T + 50 + rnd.NextDouble() * 70; }
                break;
        }
    }

    // ---- drawing ----
    static void Px(Graphics g, Brush b, float ox, float oy, float c, float r, float w = 1, float h = 1)
    {
        g.FillRectangle(b, ox + c * S, oy + r * S, w * S, h * S);
    }

    static Color Mix(Color a, int d)
    {
        Func<int, int> k = v => Math.Max(0, Math.Min(255, v + d));
        return Color.FromArgb(k(a.R), k(a.G), k(a.B));
    }

    static GraphicsPath Round(RectangleF r, float rad)
    {
        var p = new GraphicsPath(); float d = rad * 2;
        p.AddArc(r.X, r.Y, d, d, 180, 90); p.AddArc(r.Right - d, r.Y, d, d, 270, 90);
        p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90); p.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
        p.CloseFigure(); return p;
    }

    public void Draw(Graphics g, Color bg)
    {
        g.Clear(bg);
        g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
        int H = Height;
        double t = T, sinceDone = T - doneAt, sincePet = T - petAt;

        // night sky
        if (Night)
            for (int i = 0; i < stars.Length; i++)
            {
                if (stars[i].X > Width - Panel - 10) continue;
                double tw = 0.5 + 0.5 * Math.Sin(t * 1.3 + i * 1.7);
                int a = (int)((State == "sleep" ? 150 : 70) * tw);
                using (var sb = new SolidBrush(Color.FromArgb(a, 230, 230, 255)))
                    g.FillRectangle(sb, stars[i].X, stars[i].Y, i % 4 == 0 ? 2 : 1, i % 4 == 0 ? 2 : 1);
            }

        // pose
        float ox = (float)Mx, hop = 0;
        string arms = "side", eyes = "open"; float edx = 0, edy = 0; bool walkLegs = false, legs = true, blush = Hover || sincePet < 2;
        string prop = null;
        switch (Act)
        {
            case "sleep": arms = "tuck"; eyes = "closed"; legs = false; break;
            case "run": walkLegs = true; edx = (float)Dir * 2; hop = (int)(t * 8) % 2; break;
            case "walk": case "butterfly": walkLegs = true; edx = (float)Dir * 2; hop = (int)(t * 5) % 2; break;
            case "think": edx = 2; edy = -1; hop = Math.Sin(t * 4) > 0 ? 1 : 0; break;
            case "wait": arms = "up"; hop = (float)Math.Abs(Math.Sin(t * 7)) * 7; break;
            case "cheer": arms = "up"; eyes = "happy"; hop = (float)(Math.Abs(Math.Sin(t * 6)) * 6 * Math.Max(0, 1 - sinceDone / 3.5)); break;
            case "wave": arms = (int)(t * 5) % 2 == 0 ? "waveL" : "waveR"; eyes = "happy"; break;
            case "stretch": arms = "up"; eyes = "closed"; hop = -1; break;
            case "tea":
                prop = "tea";
                bool sip = (t - actStart) % 3.2 > 2.2;
                if (sip) { eyes = "closed"; prop = "sip"; }
                break;
            case "book": prop = "book"; edy = 2; edx = (float)Math.Sin(t * 1.5) * 1.5f; break;
            case "look": edx = (float)Math.Sin(t * 0.9) * 2; break;
        }
        if (Act == "stand" || Act == "tea" || Act == "look")
            if (HasMouse) { edx = Clamp((MouseX - (Mx + SW / 2)) / 60, -2, 2); edy = MouseY < 0 ? -1 : 0; }
        if (Act == "butterfly") { edx = bfX > Mx + SW / 2 ? 2 : -2; edy = -1; }
        if (sincePet < 0.8) hop = Math.Max(hop, (float)Math.Abs(Math.Sin(sincePet * 8)) * 4);
        if (sincePet < 2) eyes = "happy";
        if (eyes == "open" && Act != "sleep" && (t % 4.3) < 0.13) eyes = "closed";

        float baseY = H - 7 * S - 5;
        float oy = baseY - hop + (Act == "sleep" ? S + (Math.Sin(t * 2.2) > 0 ? 1 : 0) : 0);

        // shadow
        using (var sh = new SolidBrush(Color.FromArgb(Math.Max(20, 70 - (int)hop * 6), 0, 0, 0)))
        {
            float sw = SW - 8 - hop * 2;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.FillEllipse(sh, ox + (SW - sw) / 2, H - 6, sw, 4);
            g.SmoothingMode = SmoothingMode.None;
        }

        using (var bb = new SolidBrush(Body)) using (var lb = new SolidBrush(Leg)) using (var eb = new SolidBrush(Eye))
        {
            Px(g, bb, ox, oy, 3, 0, 8, 6);
            using (var hl = new SolidBrush(Mix(Body, 22))) Px(g, hl, ox, oy, 3, 0, 8, 0.34f); // soft top highlight
            switch (arms)
            {
                case "up": Px(g, bb, ox, oy, 1, -1, 1, 2); Px(g, bb, ox, oy, 2, 1, 1, 1); Px(g, bb, ox, oy, 12, -1, 1, 2); Px(g, bb, ox, oy, 11, 1, 1, 1); break;
                case "waveL": Px(g, bb, ox, oy, 1, -1, 1, 2); Px(g, bb, ox, oy, 2, 1, 1, 1); Px(g, bb, ox, oy, 11, 2, 2, 2); break;
                case "waveR": Px(g, bb, ox, oy, 0, 0, 1, 2); Px(g, bb, ox, oy, 1, 1, 2, 1); Px(g, bb, ox, oy, 11, 2, 2, 2); break;
                case "tuck": Px(g, bb, ox, oy, 2, 3, 1, 2); Px(g, bb, ox, oy, 11, 3, 1, 2); break;
                default: Px(g, bb, ox, oy, 1, 2, 2, 2); Px(g, bb, ox, oy, 11, 2, 2, 2); break;
            }
            if (legs)
            {
                bool alt = walkLegs && ((int)(t * (Act == "run" ? 10 : 6)) % 2 == 0);
                foreach (int c in alt ? new[] { 4, 6, 7, 9 } : new[] { 3, 5, 8, 10 }) Px(g, lb, ox, oy, c, 6);
            }
            foreach (int c in new[] { 5, 8 })
            {
                float x = ox + c * S + edx, y = oy + S + edy;
                if (eyes == "closed") g.FillRectangle(eb, x - 1, oy + 2 * S, S + 2, 2);
                else if (eyes == "happy")
                {
                    g.SmoothingMode = SmoothingMode.AntiAlias;
                    using (var pen = new Pen(Eye, 1.8f)) g.DrawLines(pen, new[] { new PointF(x - 1, y + 5), new PointF(x + 1.5f, y + 2), new PointF(x + 4, y + 5) });
                    g.SmoothingMode = SmoothingMode.None;
                }
                else { g.FillRectangle(eb, x, y, S, 2 * S); using (var wb = new SolidBrush(Color.FromArgb(200, 255, 255, 255))) g.FillRectangle(wb, x + 1, y, 1, 1); }
            }
            if (blush) using (var pb = new SolidBrush(Color.FromArgb(160, 250, 150, 150))) { Px(g, pb, ox, oy, 4, 3.3f, 1, 0.6f); Px(g, pb, ox, oy, 9, 3.3f, 1, 0.6f); }
            if (Q != null && Q.SU >= 90 && Act != "sleep")
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                using (var d = new SolidBrush(Color.FromArgb(130, 190, 245))) g.FillEllipse(d, ox + 11 * S + 1, oy - 3 + (float)(t % 1.4) * 4, 4, 6);
                g.SmoothingMode = SmoothingMode.None;
            }
            DrawProp(g, prop, ox, oy, t);
        }

        if (Act == "butterfly") DrawButterfly(g, bfX, bfY, t);

        // zzz
        if (Act == "sleep")
            for (int i = 0; i < 3; i++)
            {
                double ph = (t / 2.4 + i / 3.0) % 1;
                using (var zf = new Font("Segoe UI", 6.5f + (float)ph * 4, FontStyle.Bold))
                using (var zb = new SolidBrush(Color.FromArgb((int)(220 * (1 - ph)), 200, 200, 235)))
                    g.DrawString("z", zf, zb, ox + 11 * S + (float)ph * 18, oy - 2 - (float)ph * 14);
            }
        if (Act == "wait")
            using (var yb = new SolidBrush(Color.FromArgb(250, 200, 70))) using (var bf = new Font("Segoe UI", 11f, FontStyle.Bold))
                g.DrawString("!", bf, yb, ox + 13 * S, oy - 9);

        // particles
        g.SmoothingMode = SmoothingMode.AntiAlias;
        foreach (var p in parts)
        {
            int a = (int)(255 * Math.Min(1, p.Life / p.Max * 1.6));
            using (var pb = new SolidBrush(Color.FromArgb(a, p.C)))
                if (p.Ch != null) using (var pf = new Font("Segoe UI Symbol", p.Size)) g.DrawString(p.Ch, pf, pb, p.X, p.Y);
                else g.FillRectangle(pb, p.X, p.Y, p.Size, p.Size + ((int)(p.Life * 10) % 2));
        }
        g.SmoothingMode = SmoothingMode.None;

        // speech bubble
        string text = say; bool spin = false; Color fill = Color.FromArgb(238, 236, 232), ink = Color.FromArgb(40, 34, 30);
        if (State == "think") { text = Think[(int)(t / 4) % Think.Length] + "…"; spin = true; }
        else if (State == "tool") { text = ToolText(Detail); spin = true; }
        else if (State == "wait") { text = L.T("Waiting for you!", "Seni bekliyor!"); fill = Color.FromArgb(250, 205, 80); }
        else if (State == "done" && say == null) text = L.T("Done ✓", "Bitti ✓");
        if ((State == "think" || State == "tool") && Busy > 1) text += "  ×" + Busy;
        if (text != null) Bubble(g, text, spin, fill, ink, ox, H, t);

        DrawQuota(g, bg);
    }

    void DrawProp(Graphics g, string prop, float ox, float oy, double t)
    {
        if (prop == null) return;
        if (prop == "tea" || prop == "sip")
        {
            float cx = prop == "sip" ? 10.2f : 11.5f, cy = prop == "sip" ? 1.6f : 2.6f;
            using (var cup = new SolidBrush(Color.FromArgb(240, 240, 240))) using (var tea = new SolidBrush(Color.FromArgb(150, 70, 40)))
            {
                Px(g, cup, ox, oy, cx, cy, 2, 1.6f);
                g.FillRectangle(cup, ox + (cx + 2) * S, oy + (cy + 0.3f) * S, 2, S); // handle
                Px(g, tea, ox, oy, cx + 0.2f, cy, 1.6f, 0.35f);
            }
            for (int i = 0; i < 2; i++)
            {
                double ph = (t * 0.8 + i * 0.5) % 1;
                using (var st = new SolidBrush(Color.FromArgb((int)(150 * (1 - ph)), 220, 220, 220)))
                    g.FillRectangle(st, ox + (cx + 0.5f + i * 0.8f) * S + (float)Math.Sin(ph * 6 + i) * 1.5f, oy + cy * S - 3 - (float)ph * 9, 1, 2);
            }
        }
        else if (prop == "book")
        {
            using (var cover = new SolidBrush(Color.FromArgb(80, 120, 200))) using (var page = new SolidBrush(Color.FromArgb(245, 240, 225))) using (var line = new SolidBrush(Color.FromArgb(150, 150, 150)))
            {
                Px(g, cover, ox, oy, 3.5f, 3, 7, 2.6f);
                Px(g, page, ox, oy, 3.9f, 3.2f, 3, 2.1f); Px(g, page, ox, oy, 7.1f, 3.2f, 3, 2.1f);
                for (int i = 0; i < 3; i++) { g.FillRectangle(line, ox + 4.3f * S, oy + 3.6f * S + i * 2, 6, 1); g.FillRectangle(line, ox + 7.5f * S, oy + 3.6f * S + i * 2, 6, 1); }
                if ((t % 5) < 0.3) Px(g, page, ox, oy, 6.2f, 2.6f, 1, 2.5f); // page flip
            }
        }
    }

    static void DrawButterfly(Graphics g, float x, float y, double t)
    {
        bool up = (int)(t * 10) % 2 == 0;
        using (var w1 = new SolidBrush(Color.FromArgb(250, 190, 80))) using (var w2 = new SolidBrush(Color.FromArgb(235, 120, 160))) using (var b = new SolidBrush(Color.FromArgb(60, 40, 30)))
        {
            g.FillRectangle(w1, x - 4, y - (up ? 4 : 1), 4, up ? 4 : 2);
            g.FillRectangle(w2, x + 1, y - (up ? 4 : 1), 4, up ? 4 : 2);
            g.FillRectangle(b, x, y - 2, 1, 4);
        }
    }

    void Bubble(Graphics g, string text, bool spin, Color fill, Color ink, float ox, int H, double t)
    {
        using (var f = new Font("Segoe UI", 9f))
        {
            float tw = g.MeasureString(text, f).Width, sp = spin ? 14 : 0;
            float bw = tw + sp + 10, bh = 20, by = H / 2f - bh / 2f - 1;
            float bx = ox + SW + 9; bool left = false;
            if (bx + bw > Width - Panel - 6) { bx = ox - 9 - bw; left = true; }
            g.SmoothingMode = SmoothingMode.AntiAlias;
            using (var fb = new SolidBrush(fill)) using (var path = Round(new RectangleF(bx, by, bw, bh), 7))
            {
                g.FillPath(fb, path);
                float tyy = by + bh / 2f;
                var tail = left ? new[] { new PointF(bx + bw - 1, tyy - 4), new PointF(bx + bw + 5, tyy + 2), new PointF(bx + bw - 1, tyy + 3) }
                                : new[] { new PointF(bx + 1, tyy - 4), new PointF(bx - 5, tyy + 2), new PointF(bx + 1, tyy + 3) };
                g.FillPolygon(fb, tail);
            }
            g.SmoothingMode = SmoothingMode.None;
            var mid = new StringFormat { LineAlignment = StringAlignment.Center };
            if (spin) using (var sf = new Font("Segoe UI Symbol", 9f, FontStyle.Bold)) using (var ob = new SolidBrush(Body))
                    g.DrawString(Spin[(int)(t * 8) % Spin.Length].ToString(), sf, ob, bx + 3, by + bh / 2f, mid);
            using (var ib = new SolidBrush(ink)) g.DrawString(text, f, ib, bx + 4 + sp, by + bh / 2f, mid);
        }
    }

    static string ToolText(string tool)
    {
        if (tool.StartsWith("mcp__Claude_Browser") || tool.StartsWith("mcp__claude-in-chrome")) return L.T("Browsing", "Tarayıcıda geziyor");
        if (tool.StartsWith("mcp__computer-use")) return L.T("Looking at your screen", "Ekranına bakıyor");
        switch (tool)
        {
            case "Bash": case "PowerShell": return L.T("Running commands", "Terminalde koşturuyor");
            case "Edit": case "Write": case "NotebookEdit": return L.T("Writing code", "Kod yazıyor");
            case "Read": return L.T("Reading files", "Dosya okuyor");
            case "Grep": case "Glob": return L.T("Searching", "Arıyor");
            case "WebSearch": case "WebFetch": return L.T("Searching the web", "Webde araştırıyor");
            case "Agent": case "Task": return L.T("Called a helper", "Yardımcı çağırdı");
            case "Monitor": return L.T("Keeping watch", "Nöbet tutuyor");
            default: return tool.StartsWith("mcp__") ? L.T("Using a tool", "Araç kullanıyor") : L.T("Working", "Çalışıyor");
        }
    }

    public static readonly string[] Names = { "Claude", "Gemini", "DeepSeek" };

    // a quota changed: amount > 0 means less is left. Float "−2" / "+5" on the card.
    public void Drop_(int card, int row, int amount)
    {
        drops.RemoveAll(d => d.Card == card && d.Row == row);
        drops.Add(new Drop { Card = card, Row = row, Amount = amount, At = T });
        if (card > 0) ShowExtra(card - 1, 25);
        if (amount >= 2 && State == "idle" && say == null) Say("Nom! " + Names[card] + " −" + L.Pct(amount), 3);
    }

    void DrawQuota(Graphics g, Color bg)
    {
        drops.RemoveAll(d => T - d.At > 6);
        float cw = 184, gap = 6, x = Width - 4 - cw;
        DrawCard(g, bg, 0, Q, new RectangleF(x, 4, cw, Height - 8), Refreshing);
        for (int i = 0; i < 2; i++)
        {
            if (Extra[i] == null || vis[i] <= 0.01f) continue;
            float w = (cw + gap) * Ease(vis[i]);
            x -= w;
            var st = g.Save();
            g.SetClip(new RectangleF(x, 0, Math.Max(0, w - gap + 1), Height)); // slides out from behind the card on its right
            DrawCard(g, bg, i + 1, Extra[i], new RectangleF(x, 4, cw, Height - 8), ExtraRefreshing);
            g.Restore(st);
        }
    }

    void DrawCard(Graphics g, Color bg, int card, Quota q, RectangleF r, bool busy)
    {
        int H = Height;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var path = Round(r, 6)) using (var cb = new SolidBrush(Mix(bg, 14))) using (var pen = new Pen(Mix(bg, 30)))
        { g.FillPath(cb, path); g.DrawPath(pen, path); }
        bool stale = q == null || q.Age > (card == 0 ? 20 : 40) * 60;
        Color[] tint = { Body, Color.FromArgb(120, 150, 255), Color.FromArgb(90, 120, 255) };
        using (var gf = new Font("Segoe UI Symbol", card == 2 ? 10f : 11f, FontStyle.Bold)) using (var gb = new SolidBrush(tint[card]))
        {
            var cen = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
            g.DrawString(card == 0 ? "✻" : card == 1 ? "✦" : "D", gf, gb, (float)Math.Round(r.X + 13), (float)Math.Round(H / 2f), cen);
        }
        using (var f = new Font("Segoe UI", 8.5f)) using (var fb = new Font("Segoe UI Semibold", 9.5f)) using (var df = new Font("Segoe UI Semibold", 8f))
        using (var dim = new SolidBrush(Color.FromArgb(150, 150, 150))) using (var fg = new SolidBrush(Color.FromArgb(236, 236, 236)))
        using (var track = new SolidBrush(Mix(bg, 38)))
        {
            var mid = new StringFormat { LineAlignment = StringAlignment.Center };
            var right = new StringFormat { LineAlignment = StringAlignment.Center, Alignment = StringAlignment.Far };
            for (int i = 0; i < 2; i++)
            {
                float y = (float)Math.Round(H / 2f + (i == 0 ? -7 : 7));
                g.DrawString(i == 0 ? L.T("5h", "5s") : L.T("wk", "hf"), f, dim, r.X + 25, y, mid);
                int used = q == null ? -1 : i == 0 ? q.SU : q.WU;
                var bar = new RectangleF(r.X + 45, y - 2.5f, 42, 5);
                Drop drop = drops.Find(d => d.Card == card && d.Row == i);
                using (var bp = Round(bar, 2.5f))
                {
                    g.FillPath(track, bp);
                    int left = 100 - used;
                    if (used >= 0 && left > 0)
                    {
                        Color c = stale ? Color.Gray : used < 60 ? Color.FromArgb(108, 191, 108) : used < 85 ? Color.FromArgb(232, 172, 74) : Color.FromArgb(230, 104, 88);
                        var clip = g.Clip; g.SetClip(bp, CombineMode.Intersect);
                        using (var lg = new LinearGradientBrush(new RectangleF(bar.X - 1, bar.Y, bar.Width + 2, bar.Height), Mix(c, 40), c, LinearGradientMode.Horizontal))
                            g.FillRectangle(lg, bar.X, bar.Y, bar.Width * Math.Min(100, left) / 100f, bar.Height);
                        if (left >= 100 && !stale) // full tank: a shine sweeps across, nudging you to get to work
                        {
                            float ph = (float)((T * 0.45 + card * 0.3 + i * 0.15) % 1.0) * 1.6f - 0.3f;
                            var sh = new RectangleF(bar.X + ph * bar.Width - 8, bar.Y, 16, bar.Height);
                            using (var sb = new LinearGradientBrush(sh, Color.FromArgb(0, 255, 255, 255), Color.FromArgb(0, 255, 255, 255), LinearGradientMode.Horizontal))
                            {
                                var cb = new ColorBlend(3);
                                cb.Colors = new[] { Color.FromArgb(0, 255, 255, 255), Color.FromArgb(170, 255, 255, 255), Color.FromArgb(0, 255, 255, 255) };
                                cb.Positions = new[] { 0f, 0.5f, 1f };
                                sb.InterpolationColors = cb;
                                g.FillRectangle(sb, sh);
                            }
                        }
                        if (drop != null && T - drop.At < 1.2)
                            using (var fl = new SolidBrush(Color.FromArgb((int)(200 * (1 - (T - drop.At) / 1.2)), 255, 255, 255))) g.FillRectangle(fl, bar);
                        g.Clip = clip;
                    }
                }
                string cd = q == null ? "" : Quota.Left(i == 0 ? q.SR : q.WR); // live time until this window resets
                if (cd != "" && (drop == null || T - drop.At >= 3.5)) g.DrawString(cd, df, dim, bar.Right + 6, y, mid);
                string s = used < 0 ? (busy && q == null ? "…" : "—") : L.Pct(100 - used);
                Brush pb = stale ? dim : fg;
                SolidBrush red = null;
                Color dc = drop != null && drop.Amount < 0 ? Color.FromArgb(120, 210, 120) : Color.FromArgb(245, 120, 100);
                if (drop != null) { red = new SolidBrush(dc); pb = red; }
                g.DrawString(s, fb, pb, r.Right - 6, y, right);
                if (drop != null)
                {
                    double age = T - drop.At;
                    if (age < 3.5)
                    {
                        float pw = g.MeasureString(s, fb).Width;
                        using (var db = new SolidBrush(Color.FromArgb((int)(255 * (1 - age / 3.5)), dc)))
                            g.DrawString((drop.Amount > 0 ? "−" : "+") + Math.Abs(drop.Amount), df, db, r.Right - 6 - pw - 1, y - (float)age * 3, right);
                    }
                    red.Dispose();
                }
            }
            if (busy)
                using (var rp = new Pen(Color.FromArgb(180, tint[card]), 1.5f)) g.DrawArc(rp, r.X + 22, r.Bottom - 6, 4, 4, (float)(T * 360 % 360), 270);
        }
        g.SmoothingMode = SmoothingMode.None;
    }
}

// Invisible test: render scenarios into one PNG (no window is shown)
static class Shots
{
    public static void Render(string path)
    {
        string[] names = { "sleep", "tea", "book", "butterfly", "wave", "think", "tool", "wait", "done", "pet" };
        int w = 920, h = 40;
        var q = Quota.Load();
        using (var bmp = new Bitmap(w, h * names.Length))
        using (var g = Graphics.FromImage(bmp))
        {
            for (int i = 0; i < names.Length; i++)
            {
                var sc = new Scene(w, 3) { Q = q, Extra = Quota.LoadExtras(), NightOverride = names[i] == "sleep", Mx = 120 + i * 25, Tx = 120 + i * 25 };
                string n = names[i];
                if (n == "think" || n == "tool" || n == "wait" || n == "done" || n == "sleep") sc.SetState(n, n == "tool" ? "Edit" : "");
                else { sc.SetState("idle", ""); }
                sc.Busy = n == "tool" ? 2 : 1;
                for (int k = 0; k < 10; k++) sc.Step(0.04);
                if (n == "tea" || n == "book" || n == "butterfly" || n == "wave") sc.ForceAct(n, 20);
                if (n == "pet") { sc.Pet(); sc.Hover = true; }
                if (n == "tea") { sc.Drop_(0, 0, 2); sc.Drop_(1, 1, 3); sc.Drop_(2, 0, -5); }
                if (n == "book") { sc.ShowExtra(0, 20); }
                for (int k = 0; k < (n == "butterfly" ? 40 : n == "done" ? 12 : 8); k++) sc.Step(0.04);
                var c = g.BeginContainer();
                g.TranslateTransform(0, h * i); g.SetClip(new Rectangle(0, 0, w, h));
                sc.Draw(g, Color.FromArgb(32, 32, 32));
                g.EndContainer(c);
            }
            bmp.Save(path, ImageFormat.Png);
        }
    }
}

class Quota
{
    public int SU, WU; public string SR = "", WR = ""; public long At; // SU/WU = used %, -1 = unknown
    public double Age { get { return DateTimeOffset.UtcNow.ToUnixTimeSeconds() - At; } }

    // Gemini (agy) and DeepSeek (OpenCode Go) from the sister app Gauge: gauge.py --json (percent = remaining)
    public static Quota[] LoadExtras()
    {
        var r = new Quota[2];
        try
        {
            var d = (Dictionary<string, object>)new System.Web.Script.Serialization.JavaScriptSerializer()
                .DeserializeObject(File.ReadAllText(Path.Combine(Program.Dir, "extras.json")));
            long at = (long)Convert.ToDouble(d["updated"]);
            var agy = d["agy"] as Dictionary<string, object>;
            if (agy != null && agy["groups"] is object[])
                foreach (Dictionary<string, object> grp in (object[])agy["groups"])
                    if ((string)grp["group"] == "GEMINI MODELS") r[0] = FromGauge(grp["five_hour"], grp["weekly"], at);
            var go = d["go"] as Dictionary<string, object>;
            if (go != null && go["data"] is Dictionary<string, object>)
            {
                var gd = (Dictionary<string, object>)go["data"];
                r[1] = FromGauge(gd["five_hour"], gd["week"], at);
            }
        }
        catch { }
        return r;
    }

    static Quota FromGauge(object shortM, object longM, long at)
    {
        var q = new Quota { At = at };
        Func<object, string, object> get = (m, k) => { var x = m as Dictionary<string, object>; return x != null && x.ContainsKey(k) ? x[k] : null; };
        object sp = get(shortM, "percent"), wp = get(longM, "percent"), sr = get(shortM, "resets_at"), wr = get(longM, "resets_at");
        q.SU = sp == null ? -1 : 100 - (int)Math.Round(Convert.ToDouble(sp));
        q.WU = wp == null ? -1 : 100 - (int)Math.Round(Convert.ToDouble(wp));
        Func<object, bool, string> fmt = (v, day) =>
        {
            if (v == null) return "";
            var dt = DateTimeOffset.FromUnixTimeSeconds((long)Convert.ToDouble(v)).LocalDateTime;
            return day ? dt.ToString("d MMM HH:mm", System.Globalization.CultureInfo.InvariantCulture) : dt.ToString("HH:mm");
        };
        q.SR = fmt(sr, false); q.WR = fmt(wr, true);
        return q;
    }

    // "23:10" or "8 Dec 01:00" (local time) -> "2h 15m" / "3d 4h"
    // the first moment matching "23:10" / "8 Dec 01:00" (local time) that is not before `from`
    public static DateTime? ResetAt(string reset, DateTime from)
    {
        DateTime t;
        var ci = System.Globalization.CultureInfo.InvariantCulture;
        if (DateTime.TryParseExact(reset, "H:mm", ci, System.Globalization.DateTimeStyles.None, out t)) { t = from.Date + t.TimeOfDay; if (t < from) t = t.AddDays(1); }
        else if (DateTime.TryParseExact(reset, "d MMM H:mm", ci, System.Globalization.DateTimeStyles.None, out t)) { t = new DateTime(from.Year, t.Month, t.Day, t.Hour, t.Minute, 0); if (t < from.AddDays(-1)) t = t.AddYears(1); }
        else return null;
        return t;
    }

    // has one of this quota's windows reset since it was read? then the numbers are stale without any use
    public bool ResetSince()
    {
        var read = DateTimeOffset.FromUnixTimeSeconds(At).LocalDateTime;
        foreach (var r in new[] { SR, WR }) { var t = ResetAt(r, read); if (t != null && t.Value <= DateTime.Now) return true; }
        return false;
    }

    public static string Left(string reset)
    {
        var now = DateTime.Now;
        var rt = ResetAt(reset, now);
        if (rt == null) return "";
        var d = rt.Value - now;
        if (d.TotalMinutes < 1) return L.T("now", "şimdi");
        string D = L.T("d", "g"), H = L.T("h", "s"), M = L.T("m", "d");
        if (d.TotalDays >= 1) return (int)d.TotalDays + D + (d.Hours > 0 ? " " + d.Hours + H : "");
        if (d.TotalHours >= 1) return (int)d.TotalHours + H + " " + d.Minutes + M;
        return d.Minutes + M;
    }

    public static Quota Load()
    {
        try
        {
            string s = File.ReadAllText(Path.Combine(Program.Dir, "usage.json"));
            var m = Regex.Match(s, "\"session\":\\s*\\{\"used\":\\s*(\\d+),\\s*\"reset\":\\s*\"([^\"]*)\"\\},\\s*\"week\":\\s*\\{\"used\":\\s*(\\d+),\\s*\"reset\":\\s*\"([^\"]*)\"\\},\\s*\"at\":\\s*(\\d+)");
            if (!m.Success) return null;
            return new Quota { SU = int.Parse(m.Groups[1].Value), SR = Regex.Unescape(m.Groups[2].Value), WU = int.Parse(m.Groups[3].Value), WR = Regex.Unescape(m.Groups[4].Value), At = long.Parse(m.Groups[5].Value) };
        }
        catch { return null; }
    }
}
