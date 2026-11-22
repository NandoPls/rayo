//! Temas incluidos. Cada uno son 20 colores (80 bytes en el exe).

pub struct Palette {
    /// Nombre guardado en prefs.
    pub id: &'static str,
    /// Nombre en el panel de configuracion.
    pub label: &'static str,
    pub fg: u32,
    pub bg: u32,
    /// Cursor y acento de la barra.
    pub cursor: u32,
    pub selection: u32,
    pub ansi: [u32; 16],
    pub light: bool,
}

pub const THEMES: [Palette; 6] = [
    Palette {
        id: "rayo",
        label: "rayo",
        fg: 0xd6d9e0,
        bg: 0x0f1115,
        cursor: 0xd97757,
        selection: 0x2c3a52,
        ansi: [
            0x1b1e24, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4,
            0x5c6370, 0xef7f88, 0xb5e08f, 0xf0d197, 0x7cc2ff, 0xd79bef, 0x74d0db, 0xf2f4f8,
        ],
        light: false,
    },
    Palette {
        id: "tokyo-night",
        label: "Tokyo Night",
        fg: 0xc0caf5,
        bg: 0x1a1b26,
        cursor: 0x7aa2f7,
        selection: 0x283457,
        ansi: [
            0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
            0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
        ],
        light: false,
    },
    Palette {
        id: "catppuccin",
        label: "Catppuccin",
        fg: 0xcdd6f4,
        bg: 0x1e1e2e,
        cursor: 0xcba6f7,
        selection: 0x45475a,
        ansi: [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
            0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ],
        light: false,
    },
    Palette {
        id: "gruvbox",
        label: "Gruvbox",
        fg: 0xebdbb2,
        bg: 0x282828,
        cursor: 0xfe8019,
        selection: 0x504945,
        ansi: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
        light: false,
    },
    Palette {
        id: "nord",
        label: "Nord",
        fg: 0xd8dee9,
        bg: 0x2e3440,
        cursor: 0x88c0d0,
        selection: 0x434c5e,
        ansi: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
        light: false,
    },
    Palette {
        id: "claro",
        label: "Claro",
        fg: 0x383a42,
        bg: 0xfafafa,
        cursor: 0xd97757,
        selection: 0xd7e0ef,
        // "Blancos" oscurecidos: sobre fondo claro el blanco puro no se ve.
        ansi: [
            0x383a42, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0x8e9099,
            0x696c77, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0x7f848e,
        ],
        light: true,
    },
];

/// Indice del tema por id (o nombre visible); 0 si no existe.
pub fn find(name: &str) -> usize {
    let n = name.trim().to_ascii_lowercase();
    THEMES
        .iter()
        .position(|t| t.id == n || t.label.to_ascii_lowercase() == n)
        .unwrap_or(0)
}
