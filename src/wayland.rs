//! Portapapeles y arrastrar archivos, que winit no trae en Wayland.
//!
//! Usa la misma conexion de la ventana (Wayland solo le da el portapapeles a
//! quien tiene el foco) con una cola de eventos propia, atendida en un hilo.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{PipeReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, WlPointer},
    wl_registry::WlRegistry,
    wl_seat::{self, WlSeat},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Window;

const URIS: &str = "text/uri-list";
const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];
/// Una app que ofrece datos y no los manda no puede colgar la terminal.
const TIMEOUT: Duration = Duration::from_secs(2);
const MAX: usize = 64 << 20;

pub enum Paste {
    Text(String),
    Files(Vec<PathBuf>),
    Image,
}

struct Offer {
    obj: WlDataOffer,
    mimes: Vec<String>,
}

impl Offer {
    fn has(&self, m: &str) -> bool {
        self.mimes.iter().any(|x| x == m)
    }
}

#[derive(Default)]
struct Shared {
    /// Ultimo evento de teclado o mouse: el compositor lo exige para copiar.
    serial: u32,
    selection: Option<Offer>,
}

struct State {
    shared: Arc<Mutex<Shared>>,
    /// Ofertas anunciadas que aun no se sabe si son portapapeles o arrastre.
    fresh: HashMap<ObjectId, Vec<String>>,
    drag: Option<Offer>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    on_drop: Box<dyn Fn(Vec<PathBuf>) + Send>,
}

pub struct Clipboard {
    conn: Connection,
    qh: QueueHandle<State>,
    manager: WlDataDeviceManager,
    device: WlDataDevice,
    shared: Arc<Mutex<Shared>>,
}

impl Clipboard {
    /// La ventana debe vivir mas que el proceso del hilo: `main` termina con
    /// `process::exit` sin cerrar antes la conexion.
    pub fn new(
        window: &Window,
        on_drop: impl Fn(Vec<PathBuf>) + Send + 'static,
    ) -> Option<Clipboard> {
        let RawDisplayHandle::Wayland(d) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: es el wl_display vivo de winit (ver arriba).
        let backend = unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=5, ()).ok()?;
        let manager: WlDataDeviceManager = globals.bind(&qh, 3..=3, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut state = State {
            shared: shared.clone(),
            fresh: HashMap::new(),
            drag: None,
            keyboard: None,
            pointer: None,
            on_drop: Box::new(on_drop),
        };
        std::thread::Builder::new()
            .name("portapapeles".into())
            .spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {})
            .ok()?;
        Some(Clipboard {
            conn,
            qh,
            manager,
            device,
            shared,
        })
    }

    pub fn set_text(&self, text: &str) {
        let src = self
            .manager
            .create_data_source(&self.qh, Arc::<str>::from(text));
        for m in TEXT {
            src.offer(m.into());
        }
        let serial = self.shared.lock().unwrap().serial;
        self.device.set_selection(Some(&src), serial);
        let _ = self.conn.flush();
    }

    /// Pide los datos en `mime`. El candado se suelta antes de esperar: si lo
    /// copiado es de rayo mismo, el hilo tiene que poder responder.
    fn read(&self, pick: impl Fn(&Offer) -> Option<String>) -> Option<Vec<u8>> {
        let pipe = {
            let s = self.shared.lock().unwrap();
            let o = s.selection.as_ref()?;
            request(&self.conn, &o.obj, pick(o)?)?
        };
        read_all(pipe)
    }

    pub fn text(&self) -> Option<String> {
        let b = self.read(|o| TEXT.iter().find(|m| o.has(m)).map(|m| m.to_string()))?;
        Some(String::from_utf8_lossy(&b).into_owned()).filter(|s| !s.is_empty())
    }

    pub fn paste(&self) -> Option<Paste> {
        // Archivos copiados en Archivos (Nautilus): tambien ofrece texto.
        if let Some(b) = self.read(|o| o.has(URIS).then(|| URIS.into())) {
            let files = parse_uris(&b);
            if !files.is_empty() {
                return Some(Paste::Files(files));
            }
        }
        if let Some(t) = self.text() {
            return Some(Paste::Text(t));
        }
        let s = self.shared.lock().unwrap();
        s.selection
            .as_ref()?
            .mimes
            .iter()
            .any(|m| m.starts_with("image/"))
            .then_some(Paste::Image)
    }
}

fn request(conn: &Connection, offer: &WlDataOffer, mime: String) -> Option<PipeReader> {
    let (r, w) = std::io::pipe().ok()?;
    offer.receive(mime, w.as_fd());
    conn.flush().ok()?;
    Some(r)
}

/// Lee hasta el final, con tope de tiempo y tamaño.
fn read_all(mut r: PipeReader) -> Option<Vec<u8>> {
    let end = Instant::now() + TIMEOUT;
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        let mut p = libc::pollfd {
            fd: r.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: un solo pollfd valido durante la llamada.
        if unsafe { libc::poll(&mut p, 1, left) } <= 0 {
            return None;
        }
        match r.read(&mut buf).ok()? {
            0 => return Some(out),
            n => out.extend_from_slice(&buf[..n]),
        }
        if out.len() > MAX {
            return None;
        }
    }
}

/// `file:///ruta%20con%20espacios` por linea -> rutas. Ignora lo que no es local.
fn parse_uris(b: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(b)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("file://"))
        .filter_map(|u| u.find('/').map(|i| &u[i..]))
        .map(|p| PathBuf::from(OsString::from_vec(percent_decode(p))))
        .collect()
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|&c| (c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        st: &mut Self,
        _: &WlDataDevice,
        ev: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event;
        match ev {
            Event::DataOffer { id } => {
                st.fresh.insert(id.id(), Vec::new());
            }
            Event::Selection { id } => {
                let new = id.map(|obj| Offer {
                    mimes: st.fresh.remove(&obj.id()).unwrap_or_default(),
                    obj,
                });
                let old = std::mem::replace(&mut st.shared.lock().unwrap().selection, new);
                if let Some(o) = old {
                    o.obj.destroy();
                }
            }
            Event::Enter { serial, id, .. } => {
                let Some(obj) = id else { return };
                let mimes = st.fresh.remove(&obj.id()).unwrap_or_default();
                let o = Offer { obj, mimes };
                if o.has(URIS) {
                    o.obj.accept(serial, Some(URIS.into()));
                    o.obj.set_actions(DndAction::Copy, DndAction::Copy);
                } else {
                    o.obj.accept(serial, None);
                }
                st.drag = Some(o);
            }
            Event::Leave => {
                if let Some(o) = st.drag.take() {
                    o.obj.destroy();
                }
            }
            Event::Drop => {
                let Some(o) = st.drag.take() else { return };
                if o.has(URIS) {
                    let data = request(conn, &o.obj, URIS.into()).and_then(read_all);
                    if let Some(b) = data {
                        o.obj.finish();
                        let files = parse_uris(&b);
                        if !files.is_empty() {
                            (st.on_drop)(files);
                        }
                    }
                }
                o.obj.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        st: &mut Self,
        o: &WlDataOffer,
        ev: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = ev
            && let Some(m) = st.fresh.get_mut(&o.id())
        {
            m.push(mime_type);
        }
    }
}

impl Dispatch<WlDataSource, Arc<str>> for State {
    fn event(
        _: &mut Self,
        src: &WlDataSource,
        ev: wl_data_source::Event,
        text: &Arc<str>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wl_data_source::Event::Send { fd, .. } => {
                let text = text.clone();
                // En otro hilo: quien pega puede leer lento.
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                });
            }
            wl_data_source::Event::Cancelled => src.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        st: &mut Self,
        seat: &WlSeat,
        ev: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = ev
        {
            if !c.contains(wl_seat::Capability::Keyboard) {
                st.keyboard = None;
            } else if st.keyboard.is_none() {
                st.keyboard = Some(seat.get_keyboard(qh, ()));
            }
            if !c.contains(wl_seat::Capability::Pointer) {
                st.pointer = None;
            } else if st.pointer.is_none() {
                st.pointer = Some(seat.get_pointer(qh, ()));
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        st: &mut Self,
        _: &WlKeyboard,
        ev: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Enter { serial, .. } | wl_keyboard::Event::Key { serial, .. } =
            ev
        {
            st.shared.lock().unwrap().serial = serial;
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        st: &mut Self,
        _: &WlPointer,
        ev: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Button { serial, .. } = ev {
            st.shared.lock().unwrap().serial = serial;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore WlDataDeviceManager);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_a_rutas() {
        let b = b"# comentario\r\nfile:///tmp/mi%20foto%C3%B1.png\r\nhttps://a.com/x\r\nfile://localhost/etc/x\r\n";
        assert_eq!(
            parse_uris(b),
            [PathBuf::from("/tmp/mi fotoñ.png"), "/etc/x".into()]
        );
        assert_eq!(percent_decode("100%"), b"100%");
    }

    #[test]
    fn lectura_con_tope_de_tiempo() {
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"hola").unwrap();
        drop(w);
        assert_eq!(read_all(r).unwrap(), b"hola");
        // Nadie escribe ni cierra: no se queda esperando para siempre.
        let (r, _w) = std::io::pipe().unwrap();
        assert!(read_all(r).is_none());
    }
}
