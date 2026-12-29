# Créer un paysage

Un paysage est un monde sans bords, décrit par quelques règles : la hauteur du sol, ce qui le recouvre, ce qui y pousse. Le moteur fabrique ensuite les points autour de la caméra, en tâche de fond : fins sous les pieds, de plus en plus grossiers vers l'horizon.

La démo `vallee` montre tout ce qui suit :

```sh
cargo run --release -p dot-engine --example vallee
```

## Sommaire

- [Premier paysage](#premier-paysage)
- [Sol](#sol)
- [Herbe et fleurs](#herbe-et-fleurs)
- [Arbres et rochers](#arbres-et-rochers)
- [Eau](#eau)
- [Vent](#vent)
- [Ciel, jour et nuit](#ciel-jour-et-nuit)
- [Réglages et coût](#réglages-et-coût)

## Premier paysage

```rust,no_run
use dot_engine::nature::{Land, Plant, Soil, Turf, Water, glyphs, plants, relief};
use dot_engine::prelude::*;

fn height(place: DVec2) -> f64 {
    f64::from(relief::rolling(place / 120.0, 5, 1)) * 30.0
}

fn show(engine: &mut Engine) -> Result<(), Failure> {
    let land = Land::new(height, vec![Material::new("terre")], |spot| Soil {
        material: 0,
        color: [84, 112, 44],
        grass: 1.0 - 3.0 * spot.slope(),
    })
    .with_turf(Turf::grass(vec![glyphs::tuft(9, 0.06, 1)], 20.0, [0.2, 0.5]))
    .with_plant(Plant::new(
        vec![plants::broadleaf(8.0, [92, 122, 46], 1)],
        0.01,
        |_, soil| soil.grass,
    ))
    .with_water(Water::at(-6.0));
    engine.show_landscape(Landscape::new(land))?;
    Ok(())
}
```

`engine.show_landscape` rend la main dès que les alentours de la caméra sont prêts. Placer la caméra avant de l'appeler évite de fabriquer un endroit pour rien.

Les règles sont appelées depuis plusieurs fils, des millions de fois : elles doivent toujours rendre la même valeur au même endroit, et rester simples.

## Sol

La hauteur est une fonction de `x` et `z`, en mètres. Le module `relief` donne de quoi la composer.

| Fonction | Allure |
| --- | --- |
| `rolling` | Ondulations douces, entre -1 et 1 |
| `eroded` | Collines aux versants lissés par la pluie, entre -1 et 1 |
| `ridged` | Crêtes de montagne, entre 0 et 1 |

La deuxième règle rend un `Soil` : l'indice d'une matière, la couleur de base et la vigueur de l'herbe. Elle reçoit l'endroit et sa pente : `spot.slope()` vaut 0 sur un sol plat et 1 sur une paroi. Les matières peuvent porter une [règle de matière](MATIERES.md), dont `base` est alors la couleur donnée ici.

`land.height(place)` rend la hauteur à tout moment, et le sol est solide sans rien ajouter.

## Herbe et fleurs

Une touffe est **un seul point**, dont la police dessine plusieurs brins. `glyphs` en fabrique : `tuft` pour l'herbe et les roseaux, `sprig` et `needles` pour les feuillages, `blossom` pour les fleurs, et `glyph` pour une forme de son choix.

`Turf::grass` pousse là où le sol porte de l'herbe et en prend la couleur. `Turf::new` choisit librement où et de quelle couleur :

```rust
use dot_engine::nature::{Turf, glyphs};

// Des coquelicots dans la moitié la plus basse des prés.
let poppies = Turf::new(vec![glyphs::blossom(5)], 2.0, [0.06, 0.09], |spot, soil, rng| {
    (spot.place.y < 10.0 && rng.unit() < soil.grass).then_some([200, 40, 30])
})
.raised(0.35);
```

`raised` les pose au bout de tiges invisibles, tournées vers le ciel.

## Arbres et rochers

`Plant::new` prend des modèles, une densité par mètre carré et une règle qui rend la chance de pousser à un endroit. Les modèles viennent de `plants` (`broadleaf`, `conifer`, `bush`, `rock`), de l'éditeur ou de n'importe quel fichier `.dot`.

De près, chaque plante est un objet du monde. Au loin, elle devient quelques points fondus dans le sol, au même endroit et de la même couleur : une forêt de cent mille arbres ne coûte pas plus qu'une prairie.

Pour qu'on ne traverse pas une espèce, il faut lui donner une forme :

```rust,no_run
use dot_engine::nature::Land;
use dot_engine::prelude::*;

fn solid(land: Land) -> Landscape {
    Landscape::new(land)
        // Un tronc pour la première espèce, la forme exacte pour la deuxième.
        .with_solid(0, |_| Solid::capsule(3.0, 0.3))
        .with_solid(1, Solid::of)
}
```

`leaning(1.0, 0.2)` penche une plante avec le terrain et l'enfonce de vingt centimètres, ce qui convient aux rochers.

## Eau

`Water::at(0.0)` remplit tout ce qui passe sous l'altitude zéro. `shallow` et `deep` donnent la couleur des bords et du large, `clarity` la profondeur à laquelle le fond disparaît, `waves(0.1)` la hauteur des vagues.

L'eau reflète ce qui se voit à l'écran, et le ciel ailleurs. Elle n'arrête personne : la démo montre comment faire flotter un marcheur, avec une simple vitesse vers le haut.

## Vent

`engine.environment.wind` penche tout ce dont la matière a le mouvement `Sway`, par rafales qui traversent le paysage, et pousse les vagues.

```rust
use dot_engine::prelude::*;

let storm = Wind { direction: Vec3::X, force: 1.4, agitation: 0.9 };
let calm = Wind { force: 0.0, ..Wind::default() };
# let _ = (storm, calm);
```

## Ciel, jour et nuit

La couleur du ciel découle de la direction du soleil : midi bleu, couchant rouge, crépuscule. Il suffit de le faire tourner.

```rust,no_run
use dot_engine::prelude::*;

fn set_hour(engine: &mut Engine, hour: f32) {
    let turn = (hour - 6.0) / 12.0 * std::f32::consts::PI;
    let sun = Vec3::new(-turn.cos(), turn.sin(), -0.4);
    let moon = Vec3::new(turn.cos(), 0.2 - turn.sin(), -0.4);
    engine.environment.sun = Sun { direction: sun, ..Sun::default() };
    engine.environment.moon = Some(Moon { direction: moon, ..Moon::default() });
}
```

Quand le soleil se couche, la lune prend le relais : elle éclaire, fait de l'ombre, et sa phase suit la place du soleil. Les étoiles sortent à la fin du crépuscule ; `engine.environment.stars` règle leur éclat.

`grade.adaptation` imite l'œil qui s'habitue à l'obscurité : à 0, la nuit est aussi noire que l'éclairage le dit, à 1 elle est aussi claire que le jour.

## Réglages et coût

| Réglage | Défaut | Effet |
| --- | --- | --- |
| `land.with_spacing(0.1)` | 0,1 m | Écart entre deux points du sol, là où il est le plus fin |
| `Landscape::with_reach(6000.0)` | 6 km | Distance de vue |
| `landscape.quality` | 1 | Distance jusqu'à laquelle les carrés fins sont gardés |
| `Settings::shadow_distance` | 160 m | Distance des ombres, à augmenter pour un grand paysage |

La vallée de la démo, à perte de vue avec ombres, reflets et vent, demande une vingtaine de millions de points en mémoire et 9 à 15 ms par image en 1080p sur une RTX 3070 Ti. Elle s'ouvre en quatre secondes environ sur un processeur à vingt fils.
