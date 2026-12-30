//! Repère l'activité dans la fenêtre de Resolume, sans jamais l'interroger.
//!
//! Les touches ne sont pas lues, sauf Ctrl+S : seulement l'heure de la dernière
//! saisie, la position de la souris et l'état de ses boutons.

use std::ffi::c_void;

type Hwnd = *mut c_void;

#[repr(C)]
struct LastInput {
    size: u32,
    time: u32,
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(f: extern "system" fn(Hwnd, isize) -> i32, l: isize) -> i32;
    fn GetWindowTextW(h: Hwnd, s: *mut u16, n: i32) -> i32;
    fn GetClassNameW(h: Hwnd, s: *mut u16, n: i32) -> i32;
    fn GetWindowThreadProcessId(h: Hwnd, pid: *mut u32) -> u32;
    fn GetForegroundWindow() -> Hwnd;
    fn WindowFromPoint(p: i64) -> Hwnd;
    fn GetCursorPos(p: *mut i64) -> i32;
    fn GetLastInputInfo(i: *mut LastInput) -> i32;
    fn GetAsyncKeyState(k: i32) -> i16;
}

/// Fenêtre principale de Resolume : son processus et la composition ouverte.
#[derive(Clone, PartialEq, Debug)]
pub struct Arena {
    pub pid: u32,
    pub comp: String,
}

/// « Resolume Arena - nom (1920 x 1080, 8bpc) » → « nom ».
fn comp_name(title: &str) -> Option<String> {
    let t = title.strip_prefix("Resolume Arena - ").or_else(|| title.strip_prefix("Resolume Avenue - "))?;
    let t = t.rfind(" (").map_or(t, |i| &t[..i]);
    Some(t.trim_end_matches('*').trim().to_string())
}

fn pid(h: Hwnd) -> u32 {
    let mut p = 0;
    if !h.is_null() {
        unsafe { GetWindowThreadProcessId(h, &mut p) };
    }
    p
}

extern "system" fn visit(h: Hwnd, l: isize) -> i32 {
    let text = |f: unsafe extern "system" fn(Hwnd, *mut u16, i32) -> i32| {
        let mut b = [0u16; 512];
        let n = unsafe { f(h, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
        String::from_utf16_lossy(&b[..n])
    };
    let Some(comp) = comp_name(&text(GetWindowTextW)) else { return 1 };
    // Une page web ou un dossier pourrait porter le même titre.
    if !text(GetClassNameW).starts_with("JUCE_") {
        return 1;
    }
    unsafe { *(l as *mut Option<Arena>) = Some(Arena { pid: pid(h), comp }) };
    0
}

pub fn arena() -> Option<Arena> {
    let mut found: Option<Arena> = None;
    unsafe { EnumWindows(visit, &mut found as *mut _ as isize) };
    found
}

/// État de la souris et du clavier à un instant donné.
#[derive(Clone, Copy, Default)]
struct Input {
    time: u32,
    cursor: i64,
    button: bool,
    /// Resolume est au premier plan, ou sous la souris.
    here: bool,
}

#[derive(Default)]
pub struct Watch(Input);

/// Touche ou bouton enfoncé, ou qui l'a été depuis la dernière lecture.
fn down(k: i32) -> bool {
    unsafe { GetAsyncKeyState(k) != 0 }
}

/// Ctrl+S dans Resolume. Ctrl+Maj+S (« Enregistrer sous ») et Ctrl+Alt+S ne comptent pas.
pub fn ctrl_s(arena: u32) -> bool {
    let [s, ctrl, shift, alt] = [0x53, 0x11, 0x10, 0x12].map(down);
    s && ctrl && !shift && !alt && unsafe { pid(GetForegroundWindow()) == arena }
}

impl Watch {
    /// Vrai si l'utilisateur vient de cliquer, taper ou tourner la molette dans Resolume.
    pub fn active(&mut self, arena: u32) -> bool {
        let mut i = LastInput { size: 8, time: 0 };
        let mut cursor = 0i64;
        let button = [1, 2, 4].map(down).contains(&true);
        unsafe {
            GetLastInputInfo(&mut i);
            GetCursorPos(&mut cursor);
        }
        let here = unsafe { pid(GetForegroundWindow()) == arena || pid(WindowFromPoint(cursor)) == arena };
        self.step(Input { time: i.time, cursor, button, here })
    }

    fn step(&mut self, n: Input) -> bool {
        let o = std::mem::replace(&mut self.0, n);
        // Bouger la souris sans bouton ne modifie rien ; une saisie sans mouvement est une touche ou la molette.
        n.here && o.time != 0 && (n.button || (n.time != o.time && n.cursor == o.cursor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(comp_name("Resolume Arena - nouvelanO_autosave (3840 x 1080, 8bpc)").as_deref(), Some("nouvelanO_autosave"));
        assert_eq!(comp_name("Resolume Avenue - Show (été) (1920 x 1080, 8bpc)").as_deref(), Some("Show (été)"));
        assert_eq!(comp_name("Resolume Arena - x* (1 x 1)").as_deref(), Some("x"));
        assert_eq!(comp_name("Advanced Output"), None);
    }

    #[test]
    fn activity() {
        let mut w = Watch::default();
        let i = |time, cursor, button, here| Input { time, cursor, button, here };
        assert!(!w.step(i(10, 1, true, true)), "premier relevé");
        assert!(!w.step(i(10, 1, false, true)), "rien");
        assert!(!w.step(i(20, 2, false, true)), "souris seule");
        assert!(w.step(i(30, 2, false, true)), "touche ou molette");
        assert!(w.step(i(40, 3, true, true)), "glisser");
        assert!(w.step(i(40, 3, true, true)), "bouton tenu");
        assert!(!w.step(i(50, 3, true, false)), "ailleurs que dans Resolume");
    }
}
