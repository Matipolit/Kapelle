//! Input for an invisible screen: a Wayland client of its KWin that uses `org_kde_kwin_fake_input`,
//! by which KWin takes a pointer's and a keyboard's events from a program. The screen's KWin offers
//! it to any client (`screen::INPUT_VAR`): only the project's own apps are on it. The few messages it
//! takes are written here by hand; none of them carries a file descriptor.
//!
//! It connects to the screen's socket by its path, never to what `WAYLAND_DISPLAY` names, so what it
//! sends can't reach the desktop.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::machine::tools::screen_input::{Action, Button, Key, Point, SHIFT, us_key};

/// How long KWin may take to answer: one that has only just started takes seconds.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// Between two events an app should see one after the other.
const PACE: Duration = Duration::from_millis(12);
/// Between the clicks of a double one, and between actions.
const BEAT: Duration = Duration::from_millis(40);
/// How many moves a drag has.
const DRAG_STEPS: u32 = 12;
/// What the wheel moves by in a notch, in the compositor's units.
const NOTCH: f64 = 15.0;

const INTERFACE: &str = "org_kde_kwin_fake_input";
/// The first version with keys, and the one with characters (`keyboard_keysym`).
const WITH_KEYS: u32 = 4;
const WITH_CHARACTERS: u32 = 6;

/// The fake input's requests used here, by their number.
mod request {
    pub const AUTHENTICATE: u16 = 0;
    pub const BUTTON: u16 = 2;
    pub const AXIS: u16 = 3;
    pub const POINTER_MOTION_ABSOLUTE: u16 = 9;
    pub const KEYBOARD_KEY: u16 = 10;
    pub const KEYBOARD_KEYSYM: u16 = 12;
}

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;

/// A connection to a screen's KWin, by which it takes input.
pub struct Input {
    stream: UnixStream,
    /// What came and isn't a whole message yet.
    unread: Vec<u8>,
    next_id: u32,
    fake: u32,
    version: u32,
}

/// A message's arguments.
#[derive(Default)]
struct Args(Vec<u8>);

impl Args {
    fn uint(mut self, value: u32) -> Args {
        self.0.extend(value.to_ne_bytes());
        self
    }

    /// A number with 8 bits after the point.
    fn fixed(self, value: f64) -> Args {
        self.uint(((value * 256.0) as i32) as u32)
    }

    fn string(mut self, value: &str) -> Args {
        let length = value.len() + 1;
        self = self.uint(length as u32);
        self.0.extend(value.as_bytes());
        self.0.extend(std::iter::repeat_n(0, length.next_multiple_of(4) - value.len()));
        self
    }
}

fn uint_at(bytes: &[u8], at: usize) -> io::Result<u32> {
    let four = bytes.get(at..at + 4).and_then(|four| four.try_into().ok());
    four.map(u32::from_ne_bytes).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a message cut short"))
}

impl Input {
    /// Connects to the screen whose Wayland socket is `socket`. `Err` says why it takes no input.
    pub fn connect(socket: &Path) -> Result<Input, String> {
        let failed = |err: io::Error| format!("The invisible screen doesn't answer ({err}).");
        let stream = UnixStream::connect(socket).map_err(failed)?;
        stream.set_read_timeout(Some(ANSWER_WAIT)).and_then(|()| stream.set_write_timeout(Some(ANSWER_WAIT))).map_err(failed)?;
        let mut input = Input { stream, unread: Vec::new(), next_id: REGISTRY + 1, fake: 0, version: 0 };
        // wl_display.get_registry
        input.send(DISPLAY, 1, Args::default().uint(REGISTRY)).map_err(failed)?;
        let mut offered = None;
        input.settle(|name, interface, version| {
            if interface == INTERFACE {
                offered = Some((name, version));
            }
        })
        .map_err(failed)?;
        let (name, version) = offered.filter(|(_, version)| *version >= WITH_KEYS).ok_or("The invisible screen's KWin takes no input from programs: it is too old, or was started by an older Kapelle.")?;
        input.version = version.min(WITH_CHARACTERS);
        input.fake = input.next_id;
        input.next_id += 1;
        // wl_registry.bind
        let bind = Args::default().uint(name).string(INTERFACE).uint(input.version).uint(input.fake);
        input.send(REGISTRY, 0, bind).map_err(failed)?;
        let who = Args::default().string("Kapelle").string("The project's agent uses its apps");
        input.send(input.fake, request::AUTHENTICATE, who).map_err(failed)?;
        input.settle(|_, _, _| {}).map_err(failed)?;
        Ok(input)
    }

    fn send(&mut self, object: u32, request: u16, args: Args) -> io::Result<()> {
        let size = (8 + args.0.len()) as u32;
        let mut message = Args::default().uint(object).uint(size << 16 | u32::from(request)).0;
        message.extend(args.0);
        self.stream.write_all(&message)
    }

    /// Waits until KWin has taken what was sent; `global` hears of what it offers meanwhile.
    fn settle(&mut self, mut global: impl FnMut(u32, &str, u32)) -> io::Result<()> {
        let done = self.next_id;
        self.next_id += 1;
        // wl_display.sync
        self.send(DISPLAY, 0, Args::default().uint(done))?;
        let until = Instant::now() + ANSWER_WAIT;
        loop {
            let (object, event, body) = self.message(until)?;
            match (object, event) {
                // wl_display.error: the object, a code, what is wrong.
                (DISPLAY, 0) => return Err(io::Error::other(format!("KWin refused it: {}", String::from_utf8_lossy(body.get(12..).unwrap_or_default()).trim_end_matches('\0')))),
                // wl_registry.global: a number, the interface, its version.
                (REGISTRY, 0) => {
                    let length = uint_at(&body, 4)? as usize;
                    let interface = body.get(8..(8 + length).saturating_sub(1)).unwrap_or_default();
                    let version = uint_at(&body, 8 + length.next_multiple_of(4))?;
                    global(uint_at(&body, 0)?, &String::from_utf8_lossy(interface), version);
                }
                _ if object == done => return Ok(()),
                _ => {}
            }
        }
    }

    /// The next message: whose it is, which of its events, and its arguments.
    fn message(&mut self, until: Instant) -> io::Result<(u32, u16, Vec<u8>)> {
        loop {
            if self.unread.len() >= 8 {
                let what = uint_at(&self.unread, 4)?;
                let size = (what >> 16) as usize;
                if size < 8 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "a message with no size"));
                }
                if self.unread.len() >= size {
                    let object = uint_at(&self.unread, 0)?;
                    let body = self.unread[8..size].to_vec();
                    self.unread.drain(..size);
                    return Ok((object, what as u16, body));
                }
            }
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut read = [0; 4096];
            match self.stream.read(&mut read) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(got) => self.unread.extend(&read[..got]),
                // A signal came (a child of the service's ended): a read that has a time limit isn't
                // taken up again by itself.
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }

    /// One event of the fake input, taken by KWin before the next goes.
    fn event(&mut self, request: u16, args: Args) -> io::Result<()> {
        self.send(self.fake, request, args)?;
        self.settle(|_, _, _| {})
    }

    fn go_to(&mut self, (x, y): Point) -> io::Result<()> {
        self.event(request::POINTER_MOTION_ABSOLUTE, Args::default().fixed(x).fixed(y))
    }

    fn button(&mut self, button: Button, pressed: bool) -> io::Result<()> {
        // As evdev numbers them.
        let code = match button {
            Button::Left => 0x110,
            Button::Right => 0x111,
            Button::Middle => 0x112,
        };
        self.event(request::BUTTON, Args::default().uint(code).uint(pressed.into()))
    }

    fn key(&mut self, key: Key, pressed: bool) -> io::Result<()> {
        match key {
            Key::Code(code) => self.event(request::KEYBOARD_KEY, Args::default().uint(code).uint(pressed.into())),
            Key::Char(c) => self.event(request::KEYBOARD_KEYSYM, Args::default().uint(keysym(c)).uint(pressed.into())),
        }
    }

    fn hold(&mut self, keys: &[Key]) -> io::Result<()> {
        keys.iter().try_for_each(|key| self.key(*key, true))
    }

    fn let_go(&mut self, keys: &[Key]) -> io::Result<()> {
        keys.iter().rev().try_for_each(|key| self.key(*key, false))
    }

    /// Types a character: itself where KWin takes one, else by its key on a US keyboard.
    fn character(&mut self, c: char) -> io::Result<()> {
        if self.version >= WITH_CHARACTERS {
            self.key(Key::Char(c), true)?;
            return self.key(Key::Char(c), false);
        }
        let Some((code, shifted)) = us_key(c) else { return Ok(()) };
        let keys = if shifted { vec![Key::Code(SHIFT), Key::Code(code)] } else { vec![Key::Code(code)] };
        self.hold(&keys)?;
        self.let_go(&keys)
    }

    /// Why `actions` can't all be done on this screen, if so: nothing is done then.
    fn unable(&self, actions: &[Action]) -> Option<String> {
        if self.version >= WITH_CHARACTERS {
            return None;
        }
        let strange = actions.iter().find_map(|action| match action {
            Action::Type(text) => text.chars().find(|c| us_key(*c).is_none()),
            Action::Keys(keys) | Action::Click { keys, .. } | Action::Drag { keys, .. } => keys.iter().find_map(|key| if let Key::Char(c) = key { Some(*c) } else { None }),
            _ => None,
        });
        strange.map(|c| format!("Nothing was done: the KWin on this PC is too old to type “{c}”, only what a US keyboard has. Put such text in a file, or on the clipboard with wl-copy, and paste it."))
    }

    /// Does `actions`, one after the other, until `stop`: a key or button held is let go of first.
    /// `Err` says what stopped them.
    pub fn perform(&mut self, actions: &[Action], stop: &AtomicBool) -> Result<(), String> {
        if let Some(why) = self.unable(actions) {
            return Err(why);
        }
        for (at, action) in actions.iter().enumerate() {
            if at > 0 {
                std::thread::sleep(BEAT);
            }
            let stopped = || format!("The user stopped this at action {} of {}; those before it are done.", at + 1, actions.len());
            if stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            self.act(action, stop).map_err(|err| format!("The invisible screen stopped taking input at action {} of {}, with those before it done ({err}).", at + 1, actions.len()))?;
            if stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
        }
        Ok(())
    }

    fn act(&mut self, action: &Action, stop: &AtomicBool) -> io::Result<()> {
        let going = || !stop.load(Ordering::Relaxed);
        match action {
            Action::Move(to) => self.go_to(*to),
            Action::Click { button, times, at, keys } => {
                if let Some(at) = at {
                    self.go_to(*at)?;
                    std::thread::sleep(PACE);
                }
                self.hold(keys)?;
                for click in 0..*times {
                    if click > 0 {
                        std::thread::sleep(BEAT);
                    }
                    self.button(*button, true)?;
                    std::thread::sleep(PACE);
                    self.button(*button, false)?;
                }
                self.let_go(keys)
            }
            Action::Drag { from, to, keys } => {
                self.go_to(*from)?;
                std::thread::sleep(PACE);
                self.hold(keys)?;
                self.button(Button::Left, true)?;
                for step in 1..=DRAG_STEPS {
                    std::thread::sleep(PACE);
                    let part = f64::from(step) / f64::from(DRAG_STEPS);
                    self.go_to((from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part))?;
                }
                std::thread::sleep(BEAT);
                self.button(Button::Left, false)?;
                self.let_go(keys)
            }
            Action::Scroll { at, notches, sideways } => {
                if let Some(at) = at {
                    self.go_to(*at)?;
                }
                for _ in (0..notches.unsigned_abs()).take_while(|_| going()) {
                    std::thread::sleep(PACE);
                    self.event(request::AXIS, Args::default().uint((*sideways).into()).fixed(NOTCH * notches.signum() as f64))?;
                }
                Ok(())
            }
            Action::Type(text) => text.chars().take_while(|_| going()).try_for_each(|c| self.character(c)),
            Action::Keys(keys) => {
                self.hold(keys)?;
                std::thread::sleep(PACE);
                self.let_go(keys)
            }
            Action::Wait(ms) => {
                let until = Instant::now() + Duration::from_millis(*ms);
                while going() && Instant::now() < until {
                    std::thread::sleep(until.saturating_duration_since(Instant::now()).min(BEAT));
                }
                Ok(())
            }
        }
    }
}

/// X's number for the character `c`.
fn keysym(c: char) -> u32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32,
        _ => 0x0100_0000 + c as u32,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn a_signal_doesnt_end_the_waiting_for_an_answer() {
        extern "C" fn nothing(_: libc::c_int) {}
        let handler = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: the handler does nothing, and nobody else in the tests uses the signal.
        unsafe { libc::signal(libc::SIGUSR2, handler) };
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(ANSWER_WAIT)).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let reading = std::thread::spawn(move || {
            // SAFETY: it only names this thread.
            tell.send(unsafe { libc::pthread_self() }).unwrap();
            let mut input = Input { stream: ours, unread: Vec::new(), next_id: 0, fake: 0, version: 0 };
            input.message(Instant::now() + ANSWER_WAIT).map(|(object, event, _)| (object, event))
        });
        let reader = told.recv().unwrap();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(30));
            // SAFETY: the thread waits for what is written below, so it is still there; one that
            // ended is joined after, so its name is still good.
            unsafe { libc::pthread_kill(reader, libc::SIGUSR2) };
        }
        let mut end = Input { stream: theirs, unread: Vec::new(), next_id: 0, fake: 0, version: 0 };
        let _ = end.send(5, 2, Args::default());
        assert_eq!(reading.join().unwrap().map_err(|err| err.to_string()), Ok((5, 2)));
    }

    /// A stand-in for a KWin that offers fake input of `version`: takes one connection, answers it
    /// as KWin does, and says what the fake input was sent, each as its number and arguments.
    fn compositor(dir: &Path, version: Option<u32>) -> (std::path::PathBuf, std::thread::JoinHandle<Vec<(u16, Vec<u32>)>>) {
        let socket = dir.join("kapelle-screen-1");
        let listener = UnixListener::bind(&socket).unwrap();
        let taking = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // The same reading as the client's, of the other side's messages.
            let mut end = Input { stream, unread: Vec::new(), next_id: 0, fake: 0, version: 0 };
            let (mut fake, mut taken) = (None, Vec::new());
            while let Ok((object, request, body)) = end.message(Instant::now() + ANSWER_WAIT) {
                match (object, request) {
                    (DISPLAY, 1) => {
                        for (name, interface, version) in [(1, "wl_compositor", 6)].into_iter().chain(version.map(|version| (7, INTERFACE, version))) {
                            end.send(REGISTRY, 0, Args::default().uint(name).string(interface).uint(version)).unwrap();
                        }
                    }
                    (DISPLAY, 0) => end.send(uint_at(&body, 0).unwrap(), 0, Args::default().uint(0)).unwrap(),
                    (REGISTRY, 0) => {
                        assert_eq!(uint_at(&body, 0).unwrap(), 7);
                        fake = Some(uint_at(&body, body.len() - 4).unwrap());
                    }
                    _ if Some(object) == fake => {
                        if request != request::AUTHENTICATE {
                            taken.push((request, body.chunks(4).map(|four| u32::from_ne_bytes(four.try_into().unwrap())).collect()));
                        }
                    }
                    other => panic!("{other:?}"),
                }
            }
            taken
        });
        (socket, taking)
    }

    fn sent(version: u32, actions: &[Action]) -> Vec<(u16, Vec<u32>)> {
        let dir = tempfile::tempdir().unwrap();
        let (socket, taking) = compositor(dir.path(), Some(version));
        let mut input = Input::connect(&socket).unwrap();
        input.perform(actions, &AtomicBool::new(false)).unwrap();
        drop(input);
        taking.join().unwrap()
    }

    const KEY: u16 = request::KEYBOARD_KEY;
    const SYM: u16 = request::KEYBOARD_KEYSYM;
    const TO: u16 = request::POINTER_MOTION_ABSOLUTE;

    #[test]
    fn a_click_goes_there_and_holds_its_keys() {
        let click = Action::Click { button: Button::Left, times: 2, at: Some((10.0, 20.5)), keys: vec![Key::Code(29)] };
        assert_eq!(
            sent(6, &[click]),
            [(TO, vec![2560, 5248]), (KEY, vec![29, 1]), (request::BUTTON, vec![0x110, 1]), (request::BUTTON, vec![0x110, 0]), (request::BUTTON, vec![0x110, 1]), (request::BUTTON, vec![0x110, 0]), (KEY, vec![29, 0])]
        );
    }

    #[test]
    fn a_drag_moves_with_the_button_held() {
        let events = sent(6, &[Action::Drag { from: (0.0, 0.0), to: (120.0, 12.0), keys: Vec::new() }]);
        assert_eq!((&events[0], &events[1]), (&(TO, vec![0, 0]), &(request::BUTTON, vec![0x110, 1])));
        assert_eq!(events[2..14].iter().map(|(request, args)| (*request, args[0] / 256)).collect::<Vec<_>>(), (1..=12).map(|step| (TO, step * 10)).collect::<Vec<_>>());
        assert_eq!(events[14..], [(request::BUTTON, vec![0x110, 0])]);
    }

    #[test]
    fn the_wheel_turns_by_notches() {
        assert_eq!(sent(6, &[Action::Scroll { at: None, notches: -2, sideways: false }]), vec![(request::AXIS, vec![0, (-15 * 256_i32) as u32]); 2]);
        assert_eq!(sent(6, &[Action::Scroll { at: None, notches: 1, sideways: true }]), [(request::AXIS, vec![1, 15 * 256])]);
    }

    #[test]
    fn characters_go_as_themselves() {
        let events = sent(6, &[Action::Type("aé你\n".into()), Action::Keys(vec![Key::Code(29), Key::Code(31)])]);
        let pressed: Vec<u32> = events.iter().filter(|(request, args)| *request == SYM && args[1] == 1).map(|(_, args)| args[0]).collect();
        assert_eq!(pressed, [0x61, 0xe9, 0x0100_4f60, 0xff0d]);
        assert_eq!(events[8..], [(KEY, vec![29, 1]), (KEY, vec![31, 1]), (KEY, vec![31, 0]), (KEY, vec![29, 0])]);
    }

    #[test]
    fn an_older_kwin_types_by_a_us_keyboards_keys() {
        assert_eq!(sent(5, &[Action::Type("a!".into())]), [(KEY, vec![30, 1]), (KEY, vec![30, 0]), (KEY, vec![42, 1]), (KEY, vec![2, 1]), (KEY, vec![2, 0]), (KEY, vec![42, 0])]);
        // What it hasn't is said before anything is done.
        let dir = tempfile::tempdir().unwrap();
        let (socket, taking) = compositor(dir.path(), Some(4));
        let mut input = Input::connect(&socket).unwrap();
        let why = input.perform(&[Action::Move((1.0, 1.0)), Action::Type("é".into())], &AtomicBool::new(false)).unwrap_err();
        assert!(why.contains("Nothing was done") && why.contains('é'), "{why}");
        drop(input);
        assert_eq!(taking.join().unwrap(), []);
    }

    #[test]
    fn a_stop_ends_it_with_nothing_held() {
        let dir = tempfile::tempdir().unwrap();
        let (socket, taking) = compositor(dir.path(), Some(6));
        let mut input = Input::connect(&socket).unwrap();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let later = stop.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            later.store(true, Ordering::Relaxed);
        });
        let began = Instant::now();
        let why = input.perform(&[Action::Wait(9000), Action::Type("never".into())], &stop).unwrap_err();
        assert!(began.elapsed() < Duration::from_secs(3) && why.contains("The user stopped this at action 1 of 2"), "{why}");
        assert!(input.perform(&[Action::Keys(vec![Key::Code(29)])], &stop).is_err(), "one that waited its turn doesn't begin");
        stopper.join().unwrap();
        drop(input);
        assert_eq!(taking.join().unwrap(), []);
    }

    #[test]
    fn a_screen_that_takes_none_says_so() {
        for version in [None, Some(3)] {
            let dir = tempfile::tempdir().unwrap();
            let (socket, taking) = compositor(dir.path(), version);
            let why = Input::connect(&socket).err().unwrap();
            assert!(why.contains("takes no input"), "{why}");
            taking.join().unwrap();
        }
        assert!(Input::connect(Path::new("/nonexistent/kapelle-screen-1")).err().unwrap().contains("doesn't answer"));
    }
}
