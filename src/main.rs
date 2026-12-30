//! Resolume AutoSave
//!
//! Sauvegarde la composition dans `<nom>_autosave.avc`, à côté de l'originale, après
//! chaque clic ou touche dans Resolume, et une fois par minute pour le reste (MIDI,
//! OSC, timeline). Le fichier autosave est écrasé à chaque fois ; l'original n'est
//! jamais touché par l'autosave.
//!
//! Resolume n'est jamais écouté : dès qu'un programme ouvre son WebSocket, il lui
//! renvoie toute la composition à chaque changement et l'image se fige (0,5 s pour
//! 46 Mo). La sauvegarde, elle, ne fige rien.
//!
//! Particularité de l'API Resolume : sauvegarder vers un autre chemin agit comme un
//! « Enregistrer sous ». Après un autosave, Resolume pointe donc sur le fichier
//! autosave. Quand l'utilisateur fait Ctrl+S (ou Fichier > Enregistrer), Resolume
//! écrit dans le fichier autosave : le programme le détecte et réenregistre aussitôt
//! vers l'original. Un Ctrl+S met donc toujours l'original à jour.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const SUFFIX: &str = "_autosave";
const TICK: Duration = Duration::from_millis(50);

// ───────────────────────────── Configuration ─────────────────────────────

struct Cfg {
    host: String,
    port: u16,
    debounce: Duration,
    max_wait: Duration,
    every: Duration,
    config_xml: PathBuf,
    verbose: bool,
}

fn parse_args() -> Cfg {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    let mut c = Cfg {
        host: "127.0.0.1".into(),
        port: 8080,
        debounce: Duration::from_millis(1000),
        max_wait: Duration::from_millis(5000),
        every: Duration::from_secs(60),
        config_xml: Path::new(&home).join(r"Documents\Resolume Arena\Preferences\config.xml"),
        verbose: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| die(&format!("valeur manquante pour {a}")));
        match a.as_str() {
            "--host" => c.host = val(),
            "--port" => c.port = val().parse().unwrap_or_else(|_| die("port invalide")),
            "--debounce" => c.debounce = ms(&val()),
            "--max-wait" => c.max_wait = ms(&val()),
            "--every" => c.every = ms(&val()),
            "--ignore" => drop(val()), // ancienne option, sans objet
            "--config" => c.config_xml = PathBuf::from(val()),
            "-v" | "--verbose" => c.verbose = true,
            "-h" | "--help" => {
                println!(
                    "resolume_autosave [options]\n\
                     \x20 --port N         port du webserver Resolume (défaut 8080)\n\
                     \x20 --host H         hôte (défaut 127.0.0.1)\n\
                     \x20 --debounce MS    attente sans activité avant de sauver (défaut 1000)\n\
                     \x20 --max-wait MS    délai max entre une action et la save (défaut 5000)\n\
                     \x20 --every MS       sauvegarde de sécurité sans activité (défaut 60000, 0 = jamais)\n\
                     \x20 --config FICHIER chemin de config.xml de Resolume\n\
                     \x20 -v               afficher chaque activité détectée"
                );
                std::process::exit(0);
            }
            _ => die(&format!("option inconnue : {a} (voir --help)")),
        }
    }
    if c.max_wait < c.debounce {
        c.max_wait = c.debounce;
    }
    c
}

fn ms(s: &str) -> Duration {
    Duration::from_millis(s.parse().unwrap_or_else(|_| die("durée invalide (en ms)")))
}

fn die(msg: &str) -> ! {
    eprintln!("Erreur : {msg}");
    std::process::exit(2)
}

// ───────────────────────────── Logs ─────────────────────────────

mod icon;
mod ui;
mod watch;
use ui::K;

macro_rules! log {
    ($k:expr, $($t:tt)*) => { ui::log($k, &format!($($t)*)) };
}

// ───────────────────────────── Petits utilitaires ─────────────────────────────

/// Lit `CurrentCompositionFile` dans config.xml (Resolume le met à jour à chaque save/ouverture).
fn current_composition_file(cfg: &Path) -> Option<PathBuf> {
    let txt = std::fs::read_to_string(cfg).ok()?;
    let at = txt.find("name=\"CurrentCompositionFile\"")?;
    let rest = &txt[at..];
    let v = rest.find(" value=\"")? + 8;
    let end = rest[v..].find('"')?;
    Some(PathBuf::from(xml_unescape(&rest[v..v + end])))
}

fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find(';') else { break };
        let ent = &rest[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `C:\a b\c.avc` → `file:///C:/a%20b/c.avc` (format exigé par l'API).
fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:///");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// POST minimal en HTTP/1.1, renvoie le code de statut.
fn http_post(host: &str, port: u16, path: &str, body: &str) -> std::io::Result<u16> {
    let addr = (host, port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::new(ErrorKind::NotFound, "hôte introuvable"))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(120)))?;
    s.set_nodelay(true)?;
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: text/plain\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes())?;
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    while !buf.windows(2).any(|w| w == b"\r\n") {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let line = String::from_utf8_lossy(&buf);
    line.split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "réponse HTTP invalide"))
}

// ───────────────────────────── État de la session ─────────────────────────────

struct Session<'a> {
    cfg: &'a Cfg,
    comp_name: String,
    original: Option<PathBuf>,
    pending_since: Option<Instant>,
    last_change: Instant,
    last_save: Instant,
    retry_at: Instant,
    autosave: Option<PathBuf>,
    autosave_mtime: Option<SystemTime>,
    own_write_until: Instant,
    /// Ctrl+S vu : l'original sera enregistré à cet instant, si ce n'est pas déjà fait.
    user_save: Option<Instant>,
    warned: String,
}

impl<'a> Session<'a> {
    fn new(cfg: &'a Cfg, comp_name: String) -> Self {
        let now = Instant::now();
        let mut s = Session {
            cfg,
            comp_name,
            original: None,
            pending_since: None,
            last_change: now,
            last_save: now,
            retry_at: now,
            autosave: None,
            autosave_mtime: None,
            own_write_until: now,
            user_save: None,
            warned: String::new(),
        };
        log!(K::Ok, "Resolume trouvé · composition « {} »", s.comp_name);
        s.refresh_paths(true);
        s
    }

    /// Jusqu'à la fermeture de Resolume.
    fn run(&mut self, pid: u32) {
        let mut watch = watch::Watch::default();
        let mut look = Instant::now();
        loop {
            if watch.active(pid) {
                self.mark_change();
            }
            if watch::ctrl_s(pid) {
                // Le temps que Resolume finisse d'écrire.
                self.user_save = Some(Instant::now() + Duration::from_millis(1000));
            }
            if look.elapsed() > Duration::from_millis(500) {
                look = Instant::now();
                match watch::arena() {
                    Some(a) if a.pid == pid => {
                        if a.comp != self.comp_name {
                            self.comp_name = a.comp;
                            self.refresh_paths(false);
                        }
                    }
                    _ => return,
                }
            }
            self.tick();
            std::thread::sleep(TICK);
        }
    }

    fn mark_change(&mut self) {
        let now = Instant::now();
        if self.pending_since.is_none() {
            self.pending_since = Some(now);
            if self.cfg.verbose {
                log!(K::Dim, "activité dans Resolume");
            }
        }
        self.last_change = now;
    }

    /// Recalcule le chemin de l'original et celui du fichier autosave d'après config.xml.
    fn refresh_paths(&mut self, announce: bool) {
        let Some(cur) = current_composition_file(&self.cfg.config_xml) else { return };
        let st = stem(&cur);
        let orig = match st.strip_suffix(SUFFIX) {
            Some(base) => cur.with_file_name(format!("{base}.avc")),
            None => cur.clone(),
        };
        let auto = orig.with_file_name(format!("{}{SUFFIX}.avc", stem(&orig)));
        if self.original.as_deref() != Some(orig.as_path()) {
            if announce || self.original.is_some() {
                log!(K::Info, "Composition  {}", orig.display());
                log!(K::Info, "Autosave     {}", auto.display());
            }
            self.original = Some(orig);
        }
        if self.autosave.as_deref() != Some(auto.as_path()) {
            self.autosave_mtime = mtime(&auto);
            self.autosave = Some(auto);
        }
    }

    /// Le nom de la compo dans Resolume correspond-il bien au fichier connu ?
    /// (évite d'écrire la compo B dans l'autosave de la compo A, ou une compo jamais enregistrée)
    fn target_ok(&mut self) -> Option<(PathBuf, PathBuf)> {
        self.refresh_paths(false);
        let (orig, auto) = (self.original.clone()?, self.autosave.clone()?);
        let base = stem(&orig);
        let why = if self.comp_name != base && self.comp_name != format!("{base}{SUFFIX}") {
            Some(format!(
                "la compo « {} » n'est pas encore enregistrée (fichier connu : {}). Faites Ctrl+S une fois.",
                self.comp_name,
                orig.display()
            ))
        } else if orig.starts_with(r"C:\Program Files") {
            Some("composition d'exemple de Resolume : enregistrez-la d'abord ailleurs (Ctrl+Shift+S).".into())
        } else {
            None
        };
        match why {
            Some(w) => {
                if self.warned != w {
                    log!(K::Warn, "Autosave en pause : {w}");
                    self.warned = w;
                }
                None
            }
            None => {
                Some((orig, auto))
            }
        }
    }

    fn save_to(&mut self, target: &Path) -> Result<Duration, String> {
        let t0 = Instant::now();
        self.own_write_until = t0 + Duration::from_secs(600); // pendant la save
        let code = http_post(&self.cfg.host, self.cfg.port, "/api/v1/composition/save", &file_url(target))
            .map_err(|e| e.to_string());
        self.own_write_until = Instant::now() + Duration::from_millis(1500);
        match code? {
            200..=299 => Ok(t0.elapsed()),
            c => Err(format!("Resolume a répondu HTTP {c}")),
        }
    }

    fn save_original(&mut self, orig: &Path) {
        match self.save_to(orig) {
            Ok(d) => {
                log!(K::Save, "Ctrl+S détecté → original enregistré : {} ({} ms)", orig.display(), d.as_millis());
                self.pending_since = None;
                self.last_save = Instant::now();
            }
            Err(e) => log!(K::Err, "Échec de l'enregistrement de l'original : {e}"),
        }
        self.user_save = None;
        self.autosave_mtime = self.autosave.as_deref().and_then(mtime);
    }

    fn tick(&mut self) {
        let now = Instant::now();

        // 1) Ctrl+S de l'utilisateur : Resolume a écrit dans le fichier autosave → on met l'original à jour.
        if let Some(auto) = self.autosave.clone() {
            let m = mtime(&auto);
            if m != self.autosave_mtime {
                self.autosave_mtime = m;
                if now >= self.own_write_until && m.is_some() {
                    if let Some(orig) = self.original.clone() {
                        self.save_original(&orig);
                    }
                }
            }
        }

        // Un Ctrl+S tout proche d'un autosave se confond avec lui dans le fichier : la touche fait foi.
        if self.user_save.is_some_and(|t| now >= t) {
            self.user_save = None;
            if let Some((orig, _)) = self.target_ok() {
                self.save_original(&orig);
            }
        }

        // 2) Autosave après une courte période calme (ou au plus tard après max-wait),
        //    et de temps en temps même sans activité.
        let due = match self.pending_since {
            Some(since) => now - self.last_change >= self.cfg.debounce || now - since >= self.cfg.max_wait,
            None => !self.cfg.every.is_zero() && now - self.last_save >= self.cfg.every,
        };
        if !due || now < self.retry_at {
            return;
        }
        let safety = self.pending_since.take().is_none();
        self.last_save = now;
        let Some((_, auto)) = self.target_ok() else { return };
        match self.save_to(&auto) {
            Ok(d) => {
                self.autosave_mtime = mtime(&auto);
                self.warned.clear();
                log!(K::Save, "Autosave en {} ms{}", d.as_millis(), if safety { " · sécurité" } else { "" });
            }
            Err(e) => {
                let w = format!("Échec de l'autosave : {e}. Vérifiez Preferences > Webserver > Enable Webserver & REST API.");
                if self.warned != w {
                    log!(K::Err, "{w}");
                    self.warned = w;
                }
                self.pending_since = Some(now);
                self.retry_at = Instant::now() + Duration::from_secs(5);
            }
        }
    }
}

fn main() {
    let cfg = parse_args();
    ui::init();
    ui::intro(&[
        ("Webserver", format!("{}:{}", cfg.host, cfg.port)),
        ("Délai", format!("{} ms après ta dernière action · max {} ms", cfg.debounce.as_millis(), cfg.max_wait.as_millis())),
        ("Sécurité", if cfg.every.is_zero() { "désactivée".into() } else { format!("toutes les {} s sans action", cfg.every.as_secs()) }),
        ("Fichier", format!("<composition>{SUFFIX}.avc, à côté de l'original")),
        ("Quitter", "Ctrl+C ou fermer la fenêtre".into()),
    ]);
    let mut waiting = false;
    loop {
        if let Some(a) = watch::arena() {
            waiting = false;
            Session::new(&cfg, a.comp).run(a.pid);
            log!(K::Warn, "Resolume est fermé.");
        } else if !waiting {
            log!(K::Info, "En attente de Resolume.");
            waiting = true;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Ctrl+S juste après un autosave : l'original est quand même enregistré, une seule fois.
    #[test]
    fn ctrl_s_right_after_an_autosave() {
        let dir = std::env::temp_dir().join(format!("resolume_autosave_essai_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (orig, auto, xml) = (dir.join("a.avc"), dir.join("a_autosave.avc"), dir.join("config.xml"));
        std::fs::write(&auto, "0").unwrap();
        std::fs::write(&xml, format!("name=\"CurrentCompositionFile\" value=\"{}\"", auto.display())).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let got: Arc<Mutex<Vec<String>>> = Default::default();
        let (port, log, target) = (l.local_addr().unwrap().port(), got.clone(), auto.clone());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut b = [0u8; 4096];
                let mut t = String::new();
                while !t.contains(".avc") {
                    let n = s.read(&mut b).unwrap();
                    t.push_str(&String::from_utf8_lossy(&b[..n]));
                }
                let name = t.rsplit('/').next().unwrap().to_string();
                if name == "a_autosave.avc" {
                    std::fs::write(&target, "auto").unwrap();
                }
                log.lock().unwrap().push(name);
                s.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap();
            }
        });
        let ms = Duration::from_millis;
        let cfg = Cfg { host: "127.0.0.1".into(), port, debounce: ms(0), max_wait: ms(0), every: ms(0), config_xml: xml, verbose: false };
        let mut s = Session::new(&cfg, "a_autosave".into());
        s.mark_change();
        s.tick();
        std::thread::sleep(ms(50));
        std::fs::write(&auto, "ctrl+s").unwrap(); // Resolume écrit, dans la fenêtre d'un autosave
        s.tick();
        assert_eq!(*got.lock().unwrap(), ["a_autosave.avc"]);
        s.user_save = Some(Instant::now());
        s.tick();
        s.tick();
        assert_eq!(*got.lock().unwrap(), ["a_autosave.avc", "a.avc"]);
        assert_eq!(s.original.as_deref(), Some(orig.as_path()));
        std::fs::remove_dir_all(&dir).ok();
    }
}
