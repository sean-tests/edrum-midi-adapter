use edrum_midi_adapter::{Config, Engine};
#[cfg(unix)]
use midir::os::unix::VirtualOutput;
use midir::{MidiInput, MidiOutput, MidiOutputConnection};
use std::{
    env, fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tiny_http::{Header, Method, Request, Response, Server};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HOST: &str = "127.0.0.1:17816";
const NAME: &str = "eDrum MIDI Adapter";
struct Live {
    engine: Engine,
    out: MidiOutputConnection,
}
impl Live {
    fn hit(&mut self, id: &str, data: &[u8]) {
        let out = &mut self.out;
        self.engine.process(id, data, |m| {
            if out.send(&m).is_err() {
                FAILED.store(true, Ordering::Relaxed)
            }
        });
    }
    fn flush(&mut self) {
        let out = &mut self.out;
        self.engine.flush(|m| {
            if out.send(&m).is_err() {
                FAILED.store(true, Ordering::Relaxed)
            }
        });
    }
}
static FAILED: AtomicBool = AtomicBool::new(false);
fn output() -> Result<MidiOutputConnection> {
    let out = MidiOutput::new(NAME)?;
    #[cfg(unix)]
    return Ok(out.create_virtual(NAME)?);
    #[cfg(not(unix))]
    {
        let name = env::var("EDRUM_OUTPUT")?;
        let port = out
            .ports()
            .into_iter()
            .find(|p| out.port_name(p).ok().as_ref() == Some(&name))
            .ok_or("Set EDRUM_OUTPUT to a loopback port")?;
        Ok(out.connect(&port, NAME)?)
    }
}
fn header<'a>(req: &'a Request, key: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(key))
        .map(|h| h.value.as_str())
}
fn save(
    snapshot: &mut String,
    revision: &mut u64,
    req: &mut Request,
    path: &Path,
    cfg: &mut Config,
    live: &Arc<Mutex<Live>>,
) -> Result<()> {
    let mut body = String::new();
    use std::io::Read;
    req.as_reader().take(262145).read_to_string(&mut body)?;
    if body.len() > 262144 {
        return Err("Map too large".into());
    }
    let mut next = cfg.clone();
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Edit {
        revision: u64,
        active: String,
        profiles: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, edrum_midi_adapter::Rule>,
        >,
    }
    let edit: Edit = serde_json::from_str(&body)?;
    if edit.revision != *revision {
        return Err("This map changed in another window. Reload before editing.".into());
    }
    next.active = edit.active;
    next.profiles = edit.profiles;
    let mut engine = Engine::new(&next)?;
    let yaml = serde_yaml::to_string(&next)?;
    let tmp = path.with_extension(format!("yaml.{}.saving", std::process::id()));
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    if let Err(e) = (|| -> Result<()> {
        file.write_all(yaml.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if fs::read_to_string(path)? != *snapshot {
            return Err("YAML changed on disk. Restart the daemon to reload.".into());
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })() {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    let mut guard = live.lock().unwrap();
    engine.copy_controllers_from(&guard.engine);
    guard.flush();
    let old = std::mem::replace(&mut guard.engine, engine);
    drop(guard);
    drop(old);
    *snapshot = yaml;
    *revision += 1;
    *cfg = next;
    Ok(())
}
fn reply(req: Request, code: u16, kind: &str, text: impl Into<String>) {
    let mut res = Response::from_string(text.into()).with_status_code(code);
    for (k, v) in [
        ("Content-Type", kind),
        ("Cache-Control", "no-store"),
        ("X-Frame-Options", "DENY"),
    ] {
        res.add_header(Header::from_bytes(k, v).unwrap())
    }
    let _ = req.respond(res);
}
fn reply_png(req: Request, png: &'static [u8]) {
    let res = Response::new(
        200.into(),
        vec![
            Header::from_bytes("Content-Type", "image/png").unwrap(),
            Header::from_bytes("Cache-Control", "private, max-age=3600").unwrap(),
            Header::from_bytes("X-Frame-Options", "DENY").unwrap(),
        ],
        std::io::Cursor::new(png),
        Some(png.len()),
        None,
    );
    let _ = req.respond(res);
}
fn audition(req: &mut Request, revision: u64, cfg: &Config, live: &Arc<Mutex<Live>>) -> Result<()> {
    use std::io::Read;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Preview {
        revision: u64,
        pad: String,
        rule: edrum_midi_adapter::Rule,
        position: u8,
    }
    let mut body = String::new();
    req.as_reader().take(4097).read_to_string(&mut body)?;
    if body.len() > 4096 {
        return Err("Preview too large".into());
    }
    let edit: Preview = serde_json::from_str(&body)?;
    if edit.revision != revision || edit.position > 127 {
        return Err("Reload the map and check the position.".into());
    }
    let pad = cfg
        .pads
        .iter()
        .find(|p| p.id == edit.pad)
        .ok_or("Unknown pad")?;
    let mut preview = cfg.clone();
    preview
        .profiles
        .get_mut(&cfg.active)
        .unwrap()
        .insert(edit.pad, edit.rule.clone());
    preview.validate()?;
    let mut failed = false;
    {
        let mut guard = live.lock().unwrap();
        let Live { engine, out } = &mut *guard;
        engine.begin_audition(pad.channel, &edit.rule, edit.position, |msg| {
            failed |= out.send(&msg).is_err()
        });
    }
    // Only the control thread waits. Real hits continue during the test note.
    std::thread::sleep(Duration::from_millis(90));
    {
        let mut guard = live.lock().unwrap();
        let Live { engine, out } = &mut *guard;
        engine.end_audition(|msg| failed |= out.send(&msg).is_err());
    }
    if failed {
        FAILED.store(true, Ordering::Relaxed);
        return Err("MIDI output error".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let arg = env::args()
        .nth(1)
        .unwrap_or_else(|| "config/kit.yaml".into());
    if arg == "--ports" {
        let input = MidiInput::new(NAME)?;
        for p in input.ports() {
            println!("{}", input.port_name(&p)?)
        }
        return Ok(());
    }
    let canonical = fs::canonicalize(&arg)?;
    let path = canonical.as_path();
    let mut snapshot = fs::read_to_string(path)?;
    let mut revision = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as u64;
    let mut cfg: Config = serde_yaml::from_str(&snapshot)?;
    let engine = Engine::new(&cfg)?;
    let server = Server::http(HOST).map_err(|e| e.to_string())?;
    let live = Arc::new(Mutex::new(Live {
        engine,
        out: output()?,
    }));
    let mut inputs = Vec::new();
    let mut connected = Vec::new();
    let mut claimed = std::collections::HashSet::new();
    for (source, pattern) in &cfg.devices {
        let input = MidiInput::new(NAME)?;
        let found: Vec<_> = input
            .ports()
            .into_iter()
            .filter_map(|p| {
                let name = input.port_name(&p).ok()?;
                (name.contains(pattern) && !name.contains(NAME)).then_some((p, name))
            })
            .collect();
        if found.len() != 1 {
            eprintln!("{source}: {} matches, skipping", found.len());
            continue;
        }
        let (port, name) = found.into_iter().next().unwrap();
        if !claimed.insert(name.clone()) {
            return Err(format!("Duplicate input {name}").into());
        }
        let state = live.clone();
        let id = source.clone();
        inputs.push(input.connect(
            &port,
            NAME,
            move |_, msg, _| state.lock().unwrap().hit(&id, msg),
            (),
        )?);
        println!("{source} ← {name}");
        connected.push(source.clone());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;
    println!("http://{HOST}  →  {NAME}");
    while !stop.load(Ordering::Relaxed) {
        let Some(mut req) = server.recv_timeout(Duration::from_millis(200))? else {
            continue;
        };
        if header(&req, "Host") != Some(HOST) {
            reply(req, 403, "text/plain", "Invalid host");
            continue;
        }
        let url = req.url().to_owned();
        match (req.method().clone(), url.as_str()) {
            (Method::Get, "/") => reply(
                req,
                200,
                "text/html; charset=utf-8",
                include_str!("ui.html"),
            ),
            (Method::Get, "/assets/walnut-jazz.png") => {
                reply_png(req, include_bytes!("../docs/assets/walnut-jazz.png"));
            }
            (Method::Get, "/assets/natural-hoops-straight.png") => {
                reply_png(
                    req,
                    include_bytes!("../docs/assets/natural-hoops-straight.png"),
                );
            }
            (Method::Get, "/state") => {
                let state = serde_json::json!({
                    "config":cfg, "connected":connected, "revision":revision,
                    "failed":FAILED.load(Ordering::Relaxed)
                });
                reply(req, 200, "application/json", state.to_string());
            }
            (Method::Post, "/save" | "/audition")
                if header(&req, "Origin") == Some("http://127.0.0.1:17816")
                    && header(&req, "Content-Type") == Some("application/json") =>
            {
                if url == "/audition" {
                    match audition(&mut req, revision, &cfg, &live) {
                        Ok(()) => reply(req, 200, "text/plain", "Test hit sent"),
                        Err(e) => reply(req, 400, "text/plain", e.to_string()),
                    }
                    continue;
                }
                match save(
                    &mut snapshot,
                    &mut revision,
                    &mut req,
                    path,
                    &mut cfg,
                    &live,
                ) {
                    Ok(()) => reply(req, 200, "text/plain", revision.to_string()),
                    Err(e) => reply(req, 400, "text/plain", e.to_string()),
                }
            }
            _ => reply(req, 404, "text/plain", "Unknown request"),
        }
    }
    drop(inputs);
    live.lock().unwrap().flush();
    Ok(())
}
