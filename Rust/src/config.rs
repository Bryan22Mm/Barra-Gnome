//! Configuración: el mismo config.json que la versión de Python
//! (%LOCALAPPDATA%\BarraSuperior\config.json), así ambas comparten los ajustes.

use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::SystemTime;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("BarraSuperior");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn defaults() -> Value {
    json!({
        "efecto": "blur",
        "tinte": "tema",
        "opacidad_barra": 0,
        "opacidad_dock": 25,
        "opacidad_paneles": 70,
        "musica": true, "musica_caratula": true, "musica_artista": true, "musica_botones": true,
        "musica_progreso": true, "musica_estilo": "neon", "musica_extras": true, "musica_visualizador": true,
        "musica_ocultar_pausa": false, "musica_ancho": 130,
        "barra_ancho": 100,
        "barra_alto": 40,
        "orden": {"izquierda": ["boton", "app"], "centro": ["musica", "reloj"],
                  "derecha": ["buscar", "monitor", "iconos", "bandeja", "estado"]},
        "mostrar_boton": true, "mostrar_app": true, "mostrar_reloj": true,
        "icono_izquierdo": "linea",
        "color_barra": "original",
        "boton_izquierdo": "inicio",
        "monitor": true,
        "bandeja": true,
        "buscar": true,
        "buscar_estilo": "barra",
        "buscar_filtro": "todo",
        "buscar_opciones": 0,
        "bandeja_visibles": ["barra"],
        "reemplazar_barra": true,
        "menu_inicio": true,
        "boton_escritorio": true,
        "dock_posicion": "izquierda",
        "dock_modo": "fijo",
        "dock_iconos": 38,
        "dock_papelera": true,
        "dock_menu": true,
        "color_dock": "original",
        "fijadas": null,
    })
}

/// Orden de fábrica de los elementos de la barra ("Restablecer posiciones").
pub fn default_order() -> Value {
    defaults()["orden"].clone()
}

pub struct Config {
    v: Value,
    stamp: Option<SystemTime>,
}

impl Config {
    pub fn path() -> PathBuf {
        data_dir().join("config.json")
    }

    pub fn load() -> Self {
        let mut c = Config { v: defaults(), stamp: None };
        c.reload();
        c
    }

    fn reload(&mut self) {
        let mut v = defaults();
        let path = Self::path();
        self.stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(Value::Object(file)) = serde_json::from_str::<Value>(&text) {
                let obj = v.as_object_mut().unwrap();
                for (k, val) in file {
                    if obj.contains_key(&k) {
                        obj.insert(k, val);
                    }
                }
            }
        }
        self.v = v;
    }

    /// Vuelve a leer el archivo si lo cambió la versión de Python o el usuario. true si cambió.
    pub fn reload_if_changed(&mut self) -> bool {
        let now = std::fs::metadata(Self::path()).and_then(|m| m.modified()).ok();
        if now != self.stamp {
            self.reload();
            return true;
        }
        false
    }

    /// Guarda un valor. Se reescribe el archivo entero conservando las claves que solo usa
    /// la versión de Python.
    pub fn set(&mut self, key: &str, value: Value) {
        let path = Self::path();
        let mut file = std::fs::read_to_string(&path).ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        file[key] = value.clone();
        self.v[key] = value;
        if let Ok(text) = serde_json::to_string_pretty(&file) {
            let _ = std::fs::write(&path, text);
        }
        self.stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    }

    /// Apps fijadas en el dock (None: aún no se copiaron las de la barra de Windows).
    pub fn pinned(&self) -> Option<Vec<String>> {
        self.v.get("fijadas")?.as_array()
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
    }

    /// Lista de textos (por ejemplo "bandeja_visibles").
    pub fn list(&self, key: &str) -> Vec<String> {
        self.v.get(key).and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default()
    }

    /// Valor tal cual (Null si no existe).
    pub fn get(&self, key: &str) -> Value {
        self.v.get(key).cloned().unwrap_or(Value::Null)
    }

    pub fn str(&self, key: &str) -> &str {
        self.v.get(key).and_then(Value::as_str).unwrap_or("")
    }

    pub fn int(&self, key: &str) -> i64 {
        self.v.get(key).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.v.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// Elementos de cada zona (izquierda, centro, derecha), cada uno una sola vez.
    pub fn orden(&self) -> [Vec<String>; 3] {
        let mut seen: Vec<String> = Vec::new();
        let def = defaults();
        let mut out: [Vec<String>; 3] = Default::default();
        for (i, zone) in ["izquierda", "centro", "derecha"].iter().enumerate() {
            if let Some(list) = self.v["orden"].get(*zone).and_then(Value::as_array) {
                for n in list.iter().filter_map(Value::as_str) {
                    if !seen.iter().any(|s| s == n) {
                        seen.push(n.to_string());
                        out[i].push(n.to_string());
                    }
                }
            }
        }
        for (i, zone) in ["izquierda", "centro", "derecha"].iter().enumerate() {
            for n in def["orden"][*zone].as_array().unwrap().iter().filter_map(Value::as_str) {
                if !seen.iter().any(|s| s == n) {
                    seen.push(n.to_string());
                    out[i].push(n.to_string());
                }
            }
        }
        out
    }
}
