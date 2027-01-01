//! Recording-only command indicators. Anonymous taps carry no key code.
//! Extra physical labels are opt-in and require visible recorder controls.
use mio_pointer::{KeyEvent, PointerTrack};
const MODIFIERS: [usize; 4] = [17, 18, 91, 16];
pub fn tap(v: usize) -> bool {
    matches!(v,8|9|13|27|32..=40|45|46|48..=57|65..=90|96..=135|186..=192|219..=223|226)
}
fn typing(v: usize) -> bool {
    matches!(v,8|32|48..=57|65..=90|96..=111|186..=192|219..=223|226)
}
fn additional(v: usize) -> bool {
    matches!(v,19|20|41..=44|47|93|95|144|145|166..=183)
}
fn name(v: usize) -> Option<String> {
    Some(
        match v {
            8 => "Backspace",
            9 => "Tab",
            13 => "Enter",
            16 => "Shift",
            17 => "Ctrl",
            18 => "Alt",
            19 => "Pause",
            20 => "Caps Lock",
            27 => "Esc",
            32 => "Space",
            33 => "Page Up",
            34 => "Page Down",
            35 => "End",
            36 => "Home",
            37 => "Left",
            38 => "Up",
            39 => "Right",
            40 => "Down",
            41 => "Select",
            42 => "Print",
            43 => "Execute",
            44 => "PrtSc",
            45 => "Insert",
            46 => "Delete",
            47 => "Help",
            48..=57 | 65..=90 => return Some((v as u8 as char).to_string()),
            91 => "Win",
            93 => "Menu",
            95 => "Sleep",
            96..=105 => return Some(format!("Num {}", v - 96)),
            106 => "Num *",
            107 => "Num +",
            108 => "Num ,",
            109 => "Num -",
            110 => "Num .",
            111 => "Num /",
            112..=135 => return Some(format!("F{}", v - 111)),
            144 => "Num Lock",
            145 => "Scroll Lock",
            166 => "Back",
            167 => "Forward",
            168 => "Refresh",
            169 => "Stop",
            170 => "Search",
            171 => "Favorites",
            172 => "Browser",
            173 => "Mute",
            174 => "Volume -",
            175 => "Volume +",
            176 => "Next",
            177 => "Previous",
            178 => "Media Stop",
            179 => "Play/Pause",
            180 => "Mail",
            181 => "Media",
            182 => "App 1",
            183 => "App 2",
            186 => ";",
            187 => "=",
            188 => ",",
            189 => "-",
            190 => ".",
            191 => "/",
            192 => "\x60",
            219 => "[",
            220 | 226 => "\\",
            221 => "]",
            222 => "'",
            223 => "OEM 8",
            _ => return None,
        }
        .into(),
    )
}
struct Labels {
    held: [bool; 256],
    ignore: [bool; 256],
    prefix: bool,
    fresh: bool,
}
impl Labels {
    fn update(&mut self, time: f64, state: &[bool; 256], labels: &mut Vec<KeyEvent>) {
        if self.fresh {
            self.ignore = *state;
            self.held.fill(false);
            self.prefix = false;
            self.fresh = false;
            return;
        }
        let mut pressed = false;
        for (i, &down) in state.iter().enumerate().skip(8) {
            self.ignore[i] &= down;
            let next = down && !self.ignore[i];
            if next == self.held[i] {
                continue;
            }
            if next {
                pressed = true;
            } else {
                self.prefix = false;
            }
            self.held[i] = next;
        }
        if !pressed || self.held[17] && self.held[16] && self.held[120..=122].iter().any(|&x| x) {
            return;
        }
        let mut parts = MODIFIERS
            .iter()
            .filter(|&&i| self.held[i])
            .filter_map(|&i| name(i))
            .collect::<Vec<_>>();
        let modifiers = parts.len();
        parts.extend(
            (8..256)
                .filter(|i| self.held[*i] && !MODIFIERS.contains(i))
                .filter_map(name),
        );
        if parts.is_empty() {
            return;
        }
        if self.prefix && labels.last().is_some_and(|last| time - last.time <= 0.18) {
            labels.pop();
        }
        self.prefix = modifiers == parts.len();
        let mut text = parts.join(" + ");
        if text.len() > 256 {
            text.truncate(255);
            text.push('…');
        }
        labels.push(KeyEvent { time, text });
    }
}
pub(super) struct Commands {
    target: bool,
    held: u32,
    down: [bool; 256],
    labels: Labels,
}
impl Default for Commands {
    fn default() -> Self {
        Self {
            target: false,
            held: 0,
            down: [false; 256],
            labels: Labels {
                held: [false; 256],
                ignore: [false; 256],
                prefix: false,
                fresh: true,
            },
        }
    }
}
impl Commands {
    pub fn leave(&mut self) {
        self.held = 0;
        self.target = false;
        self.labels.fresh = true;
    }
    #[cfg(test)]
    fn sample(
        &mut self,
        track: &mut PointerTrack,
        time: f64,
        visible_controls: bool,
        pressed: impl Fn(usize) -> bool,
    ) -> bool {
        self.sample_if(track, time, visible_controls, pressed, || true)
    }
    pub fn sample_if(
        &mut self,
        track: &mut PointerTrack,
        time: f64,
        visible_controls: bool,
        pressed: impl Fn(usize) -> bool,
        still_allowed: impl FnOnce() -> bool,
    ) -> bool {
        let initial = !self.target;
        self.target = true;
        let display = visible_controls && track.display_keys.is_some();
        let (ctrl, alt, win) = (pressed(17), pressed(18), pressed(91) || pressed(92));
        let mut text_entry = false;
        let mut taps = 0;
        let shift = pressed(16);
        for i in (8..228).filter(|&i| tap(i)) {
            let down = pressed(i);
            if !initial && down && !self.down[i] {
                taps += 1;
                text_entry |= typing(i) && !ctrl && !alt && !win;
            }
            self.down[i] = down;
        }
        if display {
            self.down[17] = ctrl;
            self.down[18] = alt;
            self.down[91] = win;
            self.down[16] = shift;
            for i in (8..=183).filter(|&i| additional(i)) {
                self.down[i] = pressed(i);
            }
        }
        // Polling is not an atomic snapshot. Re-check focus and HUD visibility
        // before appending anything, including anonymous tap timestamps.
        if !still_allowed() {
            self.leave();
            return false;
        }
        track.taps.extend(std::iter::repeat_n(time, taps));
        if let Some(labels) = track.display_keys.as_mut() {
            if initial || !display {
                self.labels.fresh = true;
            }
            if display {
                self.labels.update(time, &self.down, labels);
            }
        }
        let (prefix, commands) = match (ctrl, alt, win) {
            (true, false, false) => ("Ctrl", b"ACFKNOPRSTVWXYZ".as_slice()),
            (false, true, false) => ("Alt", b"\t".as_slice()),
            (false, false, true) => ("Win", b"DEIRS".as_slice()),
            _ => ("", b"".as_slice()),
        };
        let mut held = 0;
        for (i, &key) in commands.iter().enumerate() {
            if !self.down[key as usize] {
                continue;
            }
            held |= 1 << i;
            if !initial && self.held & (1 << i) == 0 {
                let label = if key == 9 {
                    "Tab".to_owned()
                } else {
                    (key as char).to_string()
                };
                let shift = if shift { "Shift + " } else { "" };
                let event = KeyEvent {
                    time,
                    text: format!("{prefix} + {shift}{label}"),
                };
                if !display && let Some(labels) = track.display_keys.as_mut() {
                    labels.push(event.clone());
                }
                track.keys.push(event);
            }
        }
        self.held = held;
        text_entry
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhaustive_anonymous_taps_text_entry_and_shortcuts() {
        for key in 0..256usize {
            let mut commands = Commands::default();
            let mut t = PointerTrack::default();
            commands.sample(&mut t, 0., true, |_| false);
            let typing = commands.sample(&mut t, 1., true, |v| v == key);
            assert_eq!(
                typing,
                matches!(key,8|32|48..=57|65..=90|96..=111|186..=192|219..=223|226)
            );
            assert!(!commands.sample(&mut t, 1.5, true, |v| v == key));
            assert_eq!(
                t.taps.len(),
                usize::from(
                    matches!(key,8|9|13|27|32..=40|45|46|48..=57|65..=90|96..=135|186..=192|219..=223|226)
                )
            );
            commands.leave();
            assert!(!commands.sample(&mut t, 2., true, |v| v == key));
            let obj = serde_json::to_value(&t).unwrap();
            assert!(obj.get("Typing").is_none() && obj.get("DisplayKeys").is_none());
            assert_eq!(obj["Keys"], serde_json::json!([]));
            assert!(obj["Taps"].as_array().unwrap().iter().all(|v| v == 1.));
        }
        for (modifier, prefix, letters) in [
            (17, "Ctrl", "ACFKNOPRSTVWXYZ"),
            (18, "Alt", "\t"),
            (91, "Win", "DEIRS"),
            (92, "Win", "DEIRS"),
        ] {
            for key in (65..=90).chain([9]) {
                for shift in [false, true] {
                    let mut commands = Commands::default();
                    let mut t = PointerTrack {
                        typing: Some(vec![]),
                        ..Default::default()
                    };
                    commands.sample(&mut t, 0., false, |_| false);
                    for i in 1..=3 {
                        assert!(!commands.sample(&mut t, i as f64, false, |v| v == key
                            || v == modifier
                            || v == 16 && shift));
                    }
                    assert_eq!(
                        t.keys.len(),
                        usize::from(letters.as_bytes().contains(&(key as u8)))
                    );
                    if let Some(e) = t.keys.first() {
                        let name = if key == 9 {
                            "Tab".into()
                        } else {
                            (key as u8 as char).to_string()
                        };
                        assert_eq!(
                            e.text,
                            format!("{prefix} + {}{name}", if shift { "Shift + " } else { "" })
                        );
                    }
                    assert_eq!(
                        serde_json::to_value(&t).unwrap()["Typing"],
                        serde_json::json!([])
                    );
                }
            }
        }
        let mut c = Commands::default();
        let mut t = PointerTrack::default();
        c.sample(&mut t, 0., false, |_| false);
        assert!(!c.sample(&mut t, 1., false, |v| matches!(v, 17 | 18 | 65 | 9)));
        assert!(t.keys.is_empty());
    }
    #[test]
    fn focus_or_hud_change_during_poll_discards_the_entire_sample() {
        let mut commands = Commands::default();
        let mut track = PointerTrack {
            display_keys: Some(vec![]),
            ..Default::default()
        };
        commands.sample(&mut track, 0., true, |_| false);
        for keys in [&[65][..], &[17, 67], &[120], &[16, 17, 121]] {
            let pressed = |i| keys.contains(&i);
            assert!(!commands.sample_if(&mut track, 0.25, true, pressed, || false));
            // Restore with the same key held. No delayed label is allowed.
            assert!(!commands.sample(&mut track, 0.5, true, pressed));
            commands.sample(&mut track, 0.75, true, |_| false);
            assert!(track.keys.is_empty() && track.taps.is_empty());
            assert!(track.display_keys.as_ref().unwrap().is_empty());
        }
        assert!(commands.sample(&mut track, 1., true, |i| i == 65));
        assert_eq!(track.taps, [1.]);
        assert_eq!(track.display_keys.unwrap().len(), 1);
    }
    #[test]
    fn opt_in_visibility_focus_and_ime() {
        let mut commands = Commands::default();
        let mut t = PointerTrack::default();
        commands.sample(&mut t, 0., true, |i| i == 65);
        commands.sample(&mut t, 0.1, true, |_| false);
        assert!(commands.sample(&mut t, 0.2, true, |i| i == 65 || i == 66 || i == 231));
        assert_eq!(t.taps, [0.2, 0.2]);
        assert!(t.display_keys.is_none() && t.keys.is_empty());
        commands.leave();
        t.display_keys = Some(vec![]);
        for (i, keys) in [
            &[65][..],
            &[65, 17],
            &[17],
            &[],
            &[17],
            &[17, 16],
            &[17, 16, 67],
            &[],
            &[17, 16, 120],
        ]
        .iter()
        .enumerate()
        {
            commands.sample(&mut t, 1. + i as f64 * 0.05, true, |code| {
                keys.contains(&code)
            });
        }
        let labels = t.display_keys.as_ref().unwrap();
        assert_eq!(labels.last().unwrap().text, "Ctrl + Shift + C");
        let count = labels.len();
        commands.sample(&mut t, 2., false, |i| i == 70);
        assert_eq!(t.display_keys.as_ref().unwrap().len(), count);
        commands.sample(&mut t, 2.1, false, |i| i == 17 || i == 67);
        assert_eq!(
            t.display_keys.as_ref().unwrap().last().unwrap().text,
            "Ctrl + C"
        );
        for i in 0..256 {
            assert_eq!(
                name(i).is_some(),
                tap(i) || additional(i) || MODIFIERS.contains(&i)
            );
        }
    }
}
#[test]
#[ignore = "run with reference/Check.ps1 using the frozen original oracle"]
fn original_keycap_overlay() {
    let bytes = std::fs::read(std::env::var_os("MIO_KEYCAP_FIXTURES").unwrap()).unwrap();
    let cases: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(cases.len(), 523);
    for (n, case) in cases.iter().enumerate() {
        let mut labels = Commands::default().labels;
        let mut events = vec![];
        for step in case["Inputs"].as_array().unwrap() {
            let mut state = [false; 256];
            for code in step["Codes"].as_array().unwrap() {
                state[code.as_u64().unwrap() as usize] = true;
            }
            labels.update(step["Time"].as_f64().unwrap(), &state, &mut events);
        }
        let expected = case["Output"].as_array().unwrap();
        assert_eq!(events.len(), expected.len(), "fixture {n}");
        for (actual, expected) in events.iter().zip(expected) {
            assert_eq!(
                actual.time,
                expected["Time"].as_f64().unwrap(),
                "fixture {n}"
            );
            assert_eq!(
                actual.text,
                expected["Text"].as_str().unwrap(),
                "fixture {n}"
            );
        }
    }
    println!("PASS {} synthetic KeycapOverlay cases", cases.len());
}
