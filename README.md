# sw-file-direct-acces

Bibliothèque Rust en lecture seule pour extraire rapidement de fichiers
SolidWorks `.SLDPRT` modernes :

- `custom_properties(&[u8])` : uniquement la map `document.custom_properties`
  du rapport JSON, sous la forme `BTreeMap<String, Option<String>>` ;
- `png(&[u8])` : le PNG intégré, avec `Cow<[u8]>` pour ne pas copier une image
  déjà stockée sans compression ;
- `custom_properties_from_path` et `png_from_path` : variantes pratiques ;
- `benchmark_custom_properties` et `benchmark_png` : mesure avec `Instant`, hors
  lecture disque.

## Performance

Le parseur ne construit pas le répertoire complet des blocs et ne vérifie pas
les CRC sur le chemin critique. Il recherche directement le nom du bloc après
inversion des nibbles, puis décompresse uniquement le bloc ciblé. Le XML est
lu en streaming avec `quick-xml`; le DEFLATE utilise le backend Rust pur de
`flate2`.

Pour de nombreux appels, charger le fichier une fois et réutiliser le buffer :

```rust
let data = std::fs::read("part.SLDPRT")?;
let properties = sw_file_direct_acces::custom_properties(&data)?;
let image = sw_file_direct_acces::png(&data)?;
```

## Tests et mesure

Depuis la racine du projet :

```bash
cargo test --manifest-path sw-file-direct-acces/Cargo.toml
cargo run --manifest-path sw-file-direct-acces/Cargo.toml --example benchmark -- \
  sxcadmodel-Avitech-00000772.SLDPRT 1000
```

Le deuxième argument de l'exemple est le nombre d'itérations (100 par défaut).
Les tests comparent les propriétés aux valeurs de `rapport.json` et le PNG aux
aperçus déjà extraits. Si les fichiers d'exemple ne sont pas présents, les tests
d'exemple sont ignorés.

La reconstruction paramétrique complète du modèle SolidWorks n'est pas visée
par cette crate : elle extrait uniquement les propriétés demandées et le PNG.
