# Créer un monde en blocs

Un monde en blocs est une grille de cases que le jeu remplit par une règle, puis que le joueur creuse et bâtit. Il n'a pas de bords : le moteur fabrique les alentours de la caméra en tâche de fond, par morceaux de 32 cases de côté.

Il se dessine avec les mêmes points que le reste. Seules les faces visibles en produisent, et un bloc se mêle librement aux modèles, aux particules et à la lumière d'une scène ordinaire.

La démo `blocs` montre tout ce qui suit :

```sh
cargo run --release -p dot-engine --example blocs
```

## Sommaire

- [Premier monde](#premier-monde)
- [Sortes de blocs](#sortes-de-blocs)
- [Texture d'un bloc](#texture-dun-bloc)
- [Générateur](#générateur)
- [Creuser et bâtir](#creuser-et-bâtir)
- [Marcher](#marcher)
- [Lumière](#lumière)
- [Sauvegarde](#sauvegarde)
- [Réglages et coût](#réglages-et-coût)

## Premier monde

```rust,no_run
use dot_engine::nature::relief;
use dot_engine::prelude::*;

const STONE: u8 = 1;
const GRASS: u8 = 2;

fn hills(chunk: &mut Chunk) {
    for (x, z) in chunk.columns() {
        let place = DVec2::new(f64::from(x), f64::from(z));
        let ground = (relief::rolling(place / 90.0, 4, 1) * 12.0) as i32;
        chunk.fill_column(x, z, -64, ground, STONE);
        chunk.set(IVec3::new(x, ground, z), GRASS);
    }
}

fn show(engine: &mut Engine) -> Result<(), Failure> {
    let kinds = vec![
        Kind::cube("pierre", "color = ramp(noise(p * 6, 3), #5a5e63, #9a9da0)"),
        Kind::cube("herbe", "color = ramp(noise(p * 9, 3), #3d5a20, #7f9d45)"),
    ];
    engine.show_voxels(Voxels::new(Volume::new(kinds, hills)?));
    Ok(())
}
```

Une sorte de bloc est désignée par son rang dans la liste, **à partir de un**. Zéro, ou `AIR`, est une case vide. Un monde peut en mêler 254.

## Sortes de blocs

| Construction | Bloc |
| --- | --- |
| `Kind::cube(nom, règle)` | Cube plein, dont une [règle de matière](MATIERES.md) dessine les faces |
| `Kind::of(nom, matière)` | Cube plein d'une matière complète : métal, bloc uni, matière fournie |
| `Kind::water(nom)` | Eau dormante, visible par sa surface |
| `Kind::plant(nom, modèle)` | Petit modèle posé dans la case : fleur, touffe, champignon |

Et de quoi les nuancer :

| Méthode | Effet |
| --- | --- |
| `.glassy()` | Laisse voir à travers. Deux voisins n'ont pas de face entre eux, comme les vitres d'une baie |
| `.leafy()` | Laisse voir à travers en gardant les faces intérieures, comme un feuillage |
| `.passable()` | N'arrête plus personne |
| `.glowing(couleur, force, portée)` | Éclaire ce qui l'entoure. La portée se compte en cases |

Une plante est un modèle ordinaire : il se dessine dans l'[éditeur](EDITEUR.md), tient dans un cube de côté un et a son origine au centre du bas.

## Texture d'un bloc

Une règle de matière est lue en coordonnées du monde : un motif continue d'un bloc à l'autre sans raccord visible, et deux blocs voisins ne sont jamais identiques. Pour un motif qui recommence à chaque bloc, il suffit d'écrire `fract(p)`.

De près, chaque face est découpée en carrés, seize par côté au départ. Une règle qui arrondit sa position à cette grille donne des pixels nets :

```rust
use dot_engine::prelude::*;

let slab = Kind::cube(
    "dalle",
    "let q = floor(p * 16) + 0.5
     let side = step(vec(0.44, 0.44, 0.44), abs(fract(p) - 0.5))
     let rim = step(1.5, side.x + side.y + side.z)
     color = mix(ramp(patches(q * 0.37), #8d8577, #a59d8c), #4a4640, rim)
     height = -0.03 * rim",
);
let window = Kind::cube(
    "vitre",
    "let side = step(vec(0.43, 0.43, 0.43), abs(fract(p) - 0.5))
     color = #dcecf4
     density = step(1.5, side.x + side.y + side.z)",
)
.glassy();
# let _ = (slab, window);
```

Sur une face, un des trois côtés est toujours au bord de la case. Le bord de la face commence donc là où deux le sont, ce que ces règles comptent.

`height` creuse ou soulève chaque carré, `density` le retire là où elle vaut zéro : c'est ainsi que l'on ajoure un feuillage ou une vitre. `emission` fait briller une partie du bloc.

## Générateur

Le générateur reçoit un morceau vide et le remplit. Il est appelé depuis plusieurs fils, dans n'importe quel ordre : il doit toujours donner le même résultat pour le même morceau.

`Chunk` se remplit en coordonnées du monde.

| Méthode | Effet |
| --- | --- |
| `columns()` | Colonnes du morceau, une paire `(x, z)` à la fois |
| `cells()` | Toutes ses cases |
| `low()` | Sa première case, celle des plus petites coordonnées |
| `fill_column(x, z, bas, haut, sorte)` | Remplit une colonne, la dernière hauteur non comprise |
| `fill(sorte)` | Remplit tout |
| `set(case, sorte)`, `put(case, sorte)` | Change une case. `put` ne touche que les cases vides |

Écrire hors du morceau est permis et sans effet. Un arbre à cheval sur deux morceaux se plante donc deux fois, une fois dans chacun, et chacun garde sa part.

Les blocs existent entre les hauteurs -64 et 128. `Volume::with_heights` les change, `Volume::with_cell` change la taille d'une case, un mètre au départ.

## Creuser et bâtir

Le volume se partage entre le jeu et l'affichage. Une case modifiée compte aussitôt pour la physique, et se voit une ou deux images plus tard.

```rust,no_run
use dot_engine::prelude::*;
use dot_engine::voxel::AIR;

fn work(engine: &mut Engine, held: u8) {
    let Some(voxels) = engine.voxels() else { return };
    let volume = voxels.volume().clone();
    let gaze = engine.camera.rotation * Vec3::NEG_Z;
    let strike = volume.raycast(engine.camera.position, gaze, 5.0, |kind| !kind.is_liquid());
    let Some(strike) = strike else { return };
    if engine.input.pressed(Button::Left) {
        volume.set(strike.cell, AIR);
    } else if engine.input.pressed(Button::Right) {
        volume.set(strike.cell + strike.face, held);
    }
}
```

`strike.face` est la direction de la face visée : lui ajouter la case touchée donne celle où poser un bloc.

## Marcher

Les blocs solides arrêtent les personnages et les corps, sans rien ajouter. Un `Walker` ordinaire marche dessus. `stair` fixe la hauteur qu'il monte sans sauter :

```rust
use dot_engine::prelude::*;

let hero = Object {
    transform: Transform::at(DVec3::new(0.5, 20.0, 0.5)),
    walker: Some(Walker { stair: 1.05, ..Walker::default() }),
    ..Object::default()
};
# let _ = hero;
```

L'eau n'arrête personne et ne coule pas. La démo montre comment nager et comment teinter la vue sous la surface.

## Lumière

Le moteur mesure le jour qui entre par les ouvertures : une grotte s'assombrit à mesure qu'on s'y enfonce, une pièce sans fenêtre est noire. `Voxels::gloom` fixe la part de lumière qui reste au plus profond.

Un bloc `glowing` éclaire ses voisins jusqu'à sa portée. Pour qu'il paraisse allumé, sa règle doit aussi avoir une `emission`.

## Sauvegarde

Seules les cases changées par le jeu sont enregistrées, le reste se refabrique. Un fichier pèse donc quelques kilooctets, même pour un grand voyage.

```rust,no_run
use dot_engine::prelude::*;

fn keep(volume: &Volume) -> Result<(), Failure> {
    volume.save_to("monde.dotv")?;
    volume.restore_from("monde.dotv")?;
    Ok(())
}
```

Les blocs y sont retenus par leur nom : on peut en ajouter ou changer leur ordre sans perdre un monde. Un fichier abîmé ou trafiqué est refusé sans rien changer au monde en cours.

## Réglages et coût

| Réglage | Défaut | Effet |
| --- | --- | --- |
| `Voxels::with_reach(448.0)` | 320 m | Distance de vue |
| `voxels.gloom` | 0,015 | Clarté des grottes les plus profondes |
| `Settings::cube_grain` | 16 | Carrés par côté de face, vus de près. 32 au plus |
| `Settings::shadow_distance` | 160 m | Distance des ombres |

L'archipel de la démo, avec 448 m de vue, tient en six millions de points. Une image en 1080p demande 6 à 8 ms sur une RTX 3070 Ti, ombres, eau et lanternes comprises, y compris en survolant le monde à 70 m/s.
