# sw-file-direct-acces

Bibliothèque Rust en lecture seule pour extraire rapidement de fichiers
SolidWorks `.SLDPRT` et `.SLDASM` modernes :

- `custom_properties(&[u8])` : uniquement la map `document.custom_properties`
  du rapport JSON, sous la forme `BTreeMap<String, Option<String>>` ;
- `png(&[u8])` : le PNG intégré, avec `Cow<[u8]>` pour ne pas copier une image
  déjà stockée sans compression ;
- `custom_properties_from_path` et `png_from_path` : variantes pratiques.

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

## Arbre d'un assemblage

`assembly` / `assembly_from_path` lisent le bloc
`swXmlContents/COMPINSTANCETREE` d'un `.SLDASM` et reconstruisent l'arbre des
composants, sous-ensembles imbriqués compris :

```rust
let assembly = sw_file_direct_acces::assembly_from_path("assembly.SLDASM")?;
println!("configuration {:?}", assembly.configuration);
for component in &assembly.components {
    println!("{} -> {:?}", component.path, component.file_name());
    for child in &component.children {
        println!("  {}", child.path);
    }
}
```

Chaque `Component` expose son chemin d'instance complet
(`sub-2@Root/bolt-1@Sub`), le nom de fichier de la pièce, le transform 4x4
(`None` si absent ou invalide) et les drapeaux `suppressed` / `hidden`.
`Assembly::flatten()` aplatit l'arbre et `Assembly::part_count()` compte les
pièces. La configuration lue est celle enregistrée comme « most recent » ;
`assembly_with_options` permet d'en choisir une autre et de borner la
profondeur d'imbrication.

**Propriétés custom** : `Assembly::properties` contient celles du fichier
`.SLDASM` lui-même. `Component::properties` contient celles du document
référencé — pièce **ou** sous-ensemble, sans distinction de traitement —
chargées pendant le parcours depuis le fichier du composant lorsqu'il est
résolu dans le répertoire de recherche (`AssemblyOptions::search_dir`, par
défaut le dossier du fichier assemblage avec `assembly_from_path` /
`assembly_from_path_with_options`). Chaque fichier n'est lu qu'une fois
(cache) et les composants non résolus gardent une map vide.

Seul le bloc XML de l'instance tree est décompressé — aucune donnée de maillage
n'est lue. Tout est fallible et borné : pas de panic, pas de récursion
infinie (références cycliques incluses).

Pour afficher l'arbre d'un fichier :

```bash
cargo run --example assembly_tree -- assembly.SLDASM
```

## Tests et benchmark

Depuis la racine du projet :

```bash
cargo test --manifest-path sw-file-direct-acces/Cargo.toml
cargo run --manifest-path sw-file-direct-acces/Cargo.toml --example bench -- \
  sxcadmodel-Avitech-00000772.SLDPRT 1000
```

Le deuxième argument de l'exemple est le nombre d'itérations (100 par défaut).
Les tests comparent les propriétés aux valeurs de `rapport.json` et le PNG aux
aperçus déjà extraits. Si les fichiers d'exemple ne sont pas présents, les tests
d'exemple sont ignorés.

La reconstruction paramétrique complète du modèle SolidWorks n'est pas visée
par cette crate : elle extrait uniquement les propriétés demandées et le PNG.
