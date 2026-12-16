# eframe 0.38.0 con un parche

Copia de [eframe](https://github.com/emilk/egui) 0.38.0 (licencia MIT o Apache-2.0, de Emil Ernerfeldt
y colaboradores) con un único cambio en `src/native/glow_integration.rs`, marcado con `PARCHE`:

egui repinta con OpenGL todas las ventanas en cada fotograma, y cada pintado cuesta bastante CPU
(cambio de contexto e intercambio de búferes). Si lo que hay que dibujar en una ventana es idéntico
a lo último que se pintó (mismas formas, tamaño, escala y sin texturas nuevas), la ventana ya lo
está mostrando y se salta el pintado. Por si Windows perdiera el contenido, se repinta igualmente
cada 3 segundos.

Para actualizar eframe: copiar la versión nueva aquí y volver a aplicar el bloque `PARCHE`.
