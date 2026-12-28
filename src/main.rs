//! Resolume AutoSave
//!
//! Écoute le WebSocket de Resolume (aucun polling) et sauvegarde la composition dans
//! `<nom>_autosave.avc`, à côté de l'originale, à chaque changement. Le fichier
//! autosave est écrasé à chaque fois ; l'original n'est jamais touché par l'autosave.
//!
//! Particularité de l'API Resolume : sauvegarder vers un autre chemin agit comme un
//! « Enregistrer sous ». Après un autosave, Resolume pointe donc sur le fichier
//! autosave. Quand l'utilisateur fait Ctrl+S (ou Fichier > Enregistrer), Resolume
//! écrit dans le fichier autosave : le programme le détecte et réenregistre aussitôt
//! vers l'original. Un Ctrl+S met donc toujours l'original à jour.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

const SUFFIX: &str = "_autosave";
const TICK: Duration = Duration::from_millis(200);

// ───────────────────────────── Configuration ─────────────────────────────

struct Cfg {
    host: String,
    port: u16,
    debounce: Duration,
    max_wait: Duration,
    ignore: Vec<String>,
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
        ignore: vec!["/transport/position".into()],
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
            "--ignore" => c.ignore.push(val()),
            "--config" => c.config_xml = PathBuf::from(val()),
            "-v" | "--verbose" => c.verbose = true,
            "-h" | "--help" => {
                println!(
                    "resolume_autosave [options]\n\
                     \x20 --port N         port du webserver Resolume (défaut 8080)\n\
                     \x20 --host H         hôte (défaut 127.0.0.1)\n\
                     \x20 --debounce MS    attente sans changement avant de sauver (défaut 1000)\n\
                     \x20 --max-wait MS    délai max entre un changement et la save (défaut 5000)\n\
                     \x20 --ignore TEXTE   ignorer les paramètres dont le chemin contient TEXTE (répétable)\n\
                     \x20 --config FICHIER chemin de config.xml de Resolume\n\
                     \x20 -v               afficher chaque changement détecté"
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

/// Récupère les ids de tous les paramètres d'un état complet de composition.
fn collect_param_ids(v: &Value, out: &mut HashSet<u64>) {
    match v {
        Value::Object(m) => {
            if m.contains_key("valuetype") {
                if let Some(id) = m.get("id").and_then(Value::as_u64) {
                    out.insert(id);
                }
            }
            for x in m.values() {
                collect_param_ids(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_param_ids(x, out)),
        _ => {}
    }
}

// ───────────────────────────── État de la session ─────────────────────────────

/// Compteur de fréquence pour repérer les paramètres animés (LFO, automation…)
/// qui changent en continu sans action de l'utilisateur.
struct Rate {
    start: Instant,
    count: u32,
    hot: u8,
}
const RATE_WINDOW: Duration = Duration::from_secs(5);
const RATE_HOT_COUNT: u32 = 25; // > 5 mises à jour / s …
const RATE_HOT_WINDOWS: u8 = 3; // … pendant 15 s d'affilée → paramètre animé

struct Session<'a> {
    cfg: &'a Cfg,
    ws: WebSocket<TcpStream>,
    params: HashSet<u64>,
    got_full_state: bool,
    comp_name: String,
    original: Option<PathBuf>,
    pending_since: Option<Instant>,
    last_change: Instant,
    last_cause: String,
    changes: u32,
    rates: HashMap<u64, Rate>,
    muted: HashSet<u64>,
    autosave: Option<PathBuf>,
    autosave_mtime: Option<SystemTime>,
    own_write_until: Instant,
    warned: String,
}

impl<'a> Session<'a> {
    fn connect(cfg: &'a Cfg) -> Result<Self, String> {
        let addr = (cfg.host.as_str(), cfg.port)
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or("hôte introuvable")?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| e.to_string())?;
        stream.set_nodelay(true).ok();
        let mut wcfg = WebSocketConfig::default();
        wcfg.max_message_size = None; // l'état complet fait souvent > 16 Mo
        wcfg.max_frame_size = None;
        let url = format!("ws://{}:{}/api/v1", cfg.host, cfg.port);
        let (ws, _) = tungstenite::client::client_with_config(url, stream, Some(wcfg))
            .map_err(|e| format!("handshake WebSocket : {e}"))?;
        ws.get_ref().set_read_timeout(Some(TICK)).map_err(|e| e.to_string())?;
        Ok(Session {
            cfg,
            ws,
            params: HashSet::new(),
            got_full_state: false,
            comp_name: String::new(),
            original: None,
            pending_since: None,
            last_change: Instant::now(),
            last_cause: String::new(),
            changes: 0,
            rates: HashMap::new(),
            muted: HashSet::new(),
            autosave: None,
            autosave_mtime: None,
            own_write_until: Instant::now(),
            warned: String::new(),
        })
    }

    fn run(&mut self) -> Result<(), String> {
        loop {
            match self.ws.read() {
                Ok(Message::Text(t)) => self.on_text(&t)?,
                Ok(Message::Close(_)) => return Err("Resolume a fermé la connexion".into()),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => return Err(e.to_string()),
            }
            self.tick();
        }
    }

    fn send(&mut self, txt: String) -> Result<(), String> {
        // `write` met en file d'attente ; un seul flush à la fin d'un lot.
        self.ws.write(Message::Text(txt.into())).map_err(|e| e.to_string())
    }

    fn on_text(&mut self, t: &str) -> Result<(), String> {
        // Chemin rapide : ce qui défile en continu (position des clips) n'est même pas parsé.
        if t.len() < 4096 && self.cfg.ignore.iter().any(|p| t.contains(p.as_str())) {
            return Ok(());
        }
        let v: Value = match serde_json::from_str(t) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        match v.get("type").and_then(Value::as_str) {
            Some("parameter_update") => self.on_param_update(&v),
            Some(_) => {} // parameter_subscribed, sources_update, effects_update…
            None if v.get("layers").is_some() || v.get("decks").is_some() => self.on_full_state(&v)?,
            None => {}
        }
        Ok(())
    }

    /// Resolume renvoie l'état complet à la connexion et à chaque changement de
    /// structure (clip chargé, couche ajoutée, effet ajouté…).
    fn on_full_state(&mut self, v: &Value) -> Result<(), String> {
        if let Some(n) = v.pointer("/name/value").and_then(Value::as_str) {
            self.comp_name = n.to_string();
        }
        let mut ids = HashSet::with_capacity(self.params.len().max(1024));
        collect_param_ids(v, &mut ids);
        let new: Vec<u64> = ids.difference(&self.params).copied().collect();
        let structure_changed = self.got_full_state && ids != self.params;

        for id in &new {
            self.send(format!(r#"{{"action":"subscribe","parameter":"/parameter/by-id/{id}"}}"#))?;
        }
        self.ws.flush().map_err(|e| e.to_string())?;

        if !self.got_full_state {
            log!(K::Ok, "Connecté · composition « {} » · {} paramètres surveillés", self.comp_name, ui::thousands(ids.len()));
            self.got_full_state = true;
            self.refresh_paths(true);
        } else if structure_changed {
            self.mark_change("structure de la composition".into());
        }
        self.params = ids;
        Ok(())
    }

    fn on_param_update(&mut self, v: &Value) {
        let path = v.get("path").and_then(Value::as_str).unwrap_or("");
        if path == "/composition/name" {
            // Change à chaque save (Resolume renomme d'après le fichier) ou à l'ouverture d'une compo.
            if let Some(n) = v.get("value").and_then(Value::as_str) {
                if n != self.comp_name {
                    self.comp_name = n.to_string();
                    self.refresh_paths(false);
                }
            }
            return;
        }
        if self.cfg.ignore.iter().any(|p| path.contains(p.as_str())) {
            return;
        }
        let Some(id) = v.get("id").and_then(Value::as_u64) else { return };
        if self.muted.contains(&id) || self.is_animated(id, path) {
            return;
        }
        self.mark_change(path.to_string());
    }

    fn is_animated(&mut self, id: u64, path: &str) -> bool {
        let now = Instant::now();
        let r = self.rates.entry(id).or_insert(Rate { start: now, count: 0, hot: 0 });
        let el = now - r.start;
        if el >= RATE_WINDOW {
            r.hot = if el < RATE_WINDOW * 2 && r.count >= RATE_HOT_COUNT { r.hot + 1 } else { 0 };
            r.start = now;
            r.count = 0;
        }
        r.count += 1;
        if r.hot >= RATE_HOT_WINDOWS {
            self.rates.remove(&id);
            self.muted.insert(id);
            log!(K::Info, "Paramètre animé ignoré désormais : {path}");
            return true;
        }
        false
    }

    fn mark_change(&mut self, cause: String) {
        let now = Instant::now();
        if self.cfg.verbose {
            log!(K::Dim, "changement : {cause}");
        }
        if self.pending_since.is_none() {
            self.pending_since = Some(now);
        }
        self.last_change = now;
        self.last_cause = cause;
        self.changes += 1;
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
                self.warned.clear();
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

    fn tick(&mut self) {
        let now = Instant::now();

        // 1) Ctrl+S de l'utilisateur : Resolume a écrit dans le fichier autosave → on met l'original à jour.
        if let Some(auto) = self.autosave.clone() {
            let m = mtime(&auto);
            if m != self.autosave_mtime {
                self.autosave_mtime = m;
                if now >= self.own_write_until && m.is_some() {
                    if let Some(orig) = self.original.clone() {
                        match self.save_to(&orig) {
                            Ok(d) => {
                                log!(K::Save, "Ctrl+S détecté → original enregistré : {} ({} ms)", orig.display(), d.as_millis());
                                self.pending_since = None;
                                self.changes = 0;
                            }
                            Err(e) => log!(K::Err, "Échec de l'enregistrement de l'original : {e}"),
                        }
                        self.autosave_mtime = mtime(&auto);
                    }
                }
            }
        }

        // 2) Autosave après une courte période calme (ou au plus tard après max-wait).
        let Some(since) = self.pending_since else { return };
        if now - self.last_change < self.cfg.debounce && now - since < self.cfg.max_wait {
            return;
        }
        let Some((_, auto)) = self.target_ok() else {
            self.pending_since = None;
            return;
        };
        self.pending_since = None;
        let (n, cause) = (self.changes, std::mem::take(&mut self.last_cause));
        self.changes = 0;
        match self.save_to(&auto) {
            Ok(d) => {
                self.autosave_mtime = mtime(&auto);
                let extra = if n > 1 { format!(" (+{} autres)", n - 1) } else { String::new() };
                log!(K::Save, "Autosave en {} ms · {cause}{extra}", d.as_millis());
            }
            Err(e) => {
                log!(K::Err, "Échec de l'autosave : {e} · nouvel essai au prochain changement");
                self.mark_change(cause);
            }
        }
    }
}

fn main() {
    let cfg = parse_args();
    ui::init();
    ui::intro(&[
        ("Webserver", format!("{}:{}", cfg.host, cfg.port)),
        (
            "Délai",
            format!("{} ms après le dernier changement · max {} ms", cfg.debounce.as_millis(), cfg.max_wait.as_millis()),
        ),
        ("Fichier", format!("<composition>{SUFFIX}.avc, à côté de l'original")),
        ("Quitter", "Ctrl+C ou fermer la fenêtre".into()),
    ]);
    let mut waiting_logged = false;
    loop {
        match Session::connect(&cfg) {
            Ok(mut s) => {
                waiting_logged = false;
                if let Err(e) = s.run() {
                    log!(K::Warn, "Déconnecté : {e}");
                }
            }
            Err(e) => {
                if !waiting_logged {
                    log!(K::Info, "En attente de Resolume ({e}). Vérifiez Preferences > Webserver > Enable Webserver & REST API.");
                    waiting_logged = true;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
