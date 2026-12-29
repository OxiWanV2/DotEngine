# Créer un jeu

Un jeu DotEngine est un programme Rust qui décrit son état et ce qu'il fait à chaque pas. Le moteur s'occupe du reste : fenêtre, image, physique, son, manette.

## Sommaire

- [Préparer le projet](#préparer-le-projet)
- [Premier jeu](#premier-jeu)
- [Le temps](#le-temps)
- [Modèles et objets](#modèles-et-objets)
- [Caméra](#caméra)
- [Commandes](#commandes)
- [Physique](#physique)
- [Lumière](#lumière)
- [Particules](#particules)
- [Interface](#interface)
- [Son](#son)
- [Jeu en 2D](#jeu-en-2d)
- [Essayer sans fenêtre](#essayer-sans-fenêtre)
- [Tenir la cadence](#tenir-la-cadence)

## Préparer le projet

Il faut [Rust](https://rustup.rs) 1.95 ou plus récent. Sous Linux, il faut aussi les en-têtes d'ALSA et d'udev : `libasound2-dev` et `libudev-dev` sous Debian et Ubuntu, `alsa-lib-devel` et `systemd-devel` sous Fedora.

```sh
git clone https://github.com/OxiWanV2/DotEngine
cargo new mon-jeu
```

Dans `mon-jeu/Cargo.toml` :

```toml
[dependencies]
dot-engine = { path = "../DotEngine/crates/dot-engine" }

# Sans cela, le développement est très lent : le moteur manipule des millions de points.
[profile.dev.package."*"]
opt-level = 3
```

> [!NOTE]
> Le dépôt utilise des empreintes SHA-256, que cargo ne sait pas encore lire. Une dépendance `git = "..."` échoue donc : gardez une copie du dépôt à côté de votre jeu.

## Premier jeu

Une bille roule sur un plateau et ramasse des anneaux. Tout est fabriqué par le programme, sans un seul fichier.

```rust,no_run
use dot_engine::prelude::*;

struct Marble {
    ball: ObjectId,
    rings: Vec<ObjectId>,
    score: usize,
    chime: Sound,
}

impl Game for Marble {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        let size = Vec3::new(16.0, 1.0, 16.0);
        let floor = Primitive::Cuboid { size }.sample(0.06, [96, 128, 92, 255], 1);
        let floor = engine.add_model(&Model::from_dots(floor))?;
        let below = Transform::at(DVec3::new(0.0, -0.5, 0.0));
        engine.world.spawn(Object::new(floor, below).solid(Solid::cuboid(size)));

        let ball = Primitive::Sphere { radius: 0.5 }.sample(0.03, [230, 120, 60, 255], 2);
        let ball = engine.add_model(&Model::from_dots(ball))?;
        let above = Transform::at(DVec3::Y * 2.0);
        let ball = Object::new(ball, above).solid(Solid::ball(0.5)).body(Body::with_mass(5.0));
        let ball = engine.world.spawn(ball);

        let ring = Primitive::Torus { radius: 0.3, tube: 0.1 };
        let ring = ring.sample(0.02, [255, 214, 64, 255], 3);
        let ring = engine.add_model(&Model::from_dots(ring))?;
        let mut rings = Vec::new();
        for index in 0..8 {
            let turn = f64::from(index) * std::f64::consts::TAU / 8.0;
            let place = DVec3::new(turn.cos() * 5.0, 0.6, turn.sin() * 5.0);
            rings.push(engine.world.spawn(Object::new(ring, Transform::at(place))));
        }

        engine.camera = Camera::looking_at(DVec3::new(0.0, 9.0, 11.0), DVec3::ZERO);
        Ok(Self { ball, rings, score: 0, chime: Synth::chime().render() })
    }

    fn step(&mut self, engine: &mut Engine) {
        let wish = engine.input.direction();
        let ball = &mut engine.world[self.ball];
        if let Some(body) = &mut ball.body {
            body.velocity += Vec3::new(wish.x, 0.0, -wish.y) * 12.0 * engine.clock.delta();
        }
        if ball.transform.position.y < -5.0 {
            ball.transform.position = DVec3::Y * 2.0;
            ball.body = Some(Body::with_mass(5.0));
        }
        let place = ball.transform.position;
        self.rings.retain(|ring| {
            let is_taken = engine.world.place(*ring).position.distance(place) < 0.9;
            if is_taken {
                engine.world.remove(*ring);
                engine.audio.play(Play::new(&self.chime));
                self.score += 1;
            }
            !is_taken
        });
    }

    fn frame(&mut self, engine: &mut Engine) {
        let corner = engine.hud.at(Anchor::TopLeft, 12.0);
        let text = format!("Anneaux : {} / 8", self.score);
        engine.hud.text(corner, &text, &Style::default());
    }
}

fn main() -> Result<(), Failure> {
    run::<Marble>(Config { title: "Ma bille".into(), ..Config::default() })
}
```

`cargo run --release` ouvre la fenêtre. On joue au clavier, avec les flèches ou les touches ZQSD, ou à la manette.

## Le temps

`step` est appelé un nombre fixe de fois par seconde, 60 par défaut : les règles du jeu et la physique donnent le même résultat sur toutes les machines. `frame` est appelé une fois par image, juste avant de la dessiner : c'est la place de l'interface et du regard à la souris.

Entre deux pas, le moteur fait glisser les objets et la caméra. Trois réglages utiles :

| Code | Effet |
| --- | --- |
| `engine.clock.speed = 0.2` | Ralenti. À 0, le jeu est en pause mais `frame` continue. |
| `engine.world.snap(id)` | L'objet vient de se téléporter : il ne glisse pas. |
| `engine.cut()` | La caméra vient de changer de place : elle ne glisse pas. |

## Modèles et objets

Un **modèle** est un ensemble de points, chargé une fois. Un **objet** est un exemplaire posé dans le monde. Mille objets du même modèle ne coûtent la mémoire que d'un seul.

```rust,no_run
use dot_engine::prelude::*;

fn furnish(engine: &mut Engine) -> Result<(), Failure> {
    let (chest, solid) = engine.load_solid("coffre.dotm")?;
    for index in 0..10 {
        let place = Transform::at(DVec3::X * f64::from(index) * 2.0);
        engine.world.spawn(Object::new(chest, place).solid(solid.clone()).named("coffre"));
    }
    let torch = engine.load("torche.dotm")?;
    if let Some(first) = engine.world.find("coffre") {
        let lid = Transform::at(DVec3::Y * 0.6);
        engine.world.spawn_in(first, Object::new(torch, lid));
    }
    Ok(())
}
```

`load` lit dans le dossier `assets`, réglable par `Config::assets`, et ne peut rien lire ailleurs : un niveau téléchargé ne peut pas désigner un fichier du joueur. Les modèles viennent de l'[éditeur](EDITEUR.md), de l'[outil de conversion](OUTIL.md) ou du code.

Un objet a une place, une teinte, une lampe, un solide et des enfants. `world.attach_to_group` accroche un objet à une partie d'un modèle, comme une épée à une main.

Un modèle animé se joue par le nom de ses animations. Les changements se fondent tout seuls :

```rust
use dot_engine::prelude::*;

fn walk(object: &mut Object, is_moving: bool) {
    object.animator.play(if is_moving { "marcher" } else { "attendre" });
}
```

## Caméra

```rust
use dot_engine::prelude::*;

fn film(engine: &mut Engine, hero: ObjectId) {
    let hero = engine.world.shown(hero).position;
    engine.camera = Camera::looking_at(hero + DVec3::new(0.0, 3.0, 6.0), hero).with_fov(60.0);
}
```

`world.place` rend la place d'un objet au dernier pas, `world.shown` sa place à l'image. Une caméra réglée dans `frame` suit donc `shown`.

`camera.ray(engine.input.mouse(), engine.window.size())` rend le rayon qui part sous le pointeur, à donner à `world.raycast` pour cliquer sur un objet.

## Commandes

```rust
use dot_engine::prelude::*;

fn set_up(engine: &mut Engine) {
    engine.input.bind("sauter", [Key::Space, Key::ArrowUp]);
    engine.window.captures_mouse = true;
}

fn read(engine: &Engine) -> (Vec2, bool, bool) {
    let input = &engine.input;
    let wants_jump = input.action("sauter").pressed || input.pressed(Pad::South);
    (input.direction(), wants_jump, input.pressed('r'))
}
```

- `held` : la commande est tenue. `pressed` et `released` : elle vient de changer. Un appui est vu une seule fois, même très bref.
- `Key::KeyW` désigne une touche par sa **place**, la même sur tous les claviers. `'r'` désigne la touche où est **écrit** R.
- `direction()` réunit les flèches, ZQSD ou WASD, et le stick gauche de la manette.
- `motion()` et `stick(Side::Right)` servent au regard, `wheel()` à la molette.

## Physique

Un objet sans `solid` se traverse. Avec un solide, il arrête les autres. Avec un `body` en plus, il tombe, roule, s'empile et se fait pousser. Avec un `walker`, c'est un personnage.

| Solide | Usage |
| --- | --- |
| `Solid::cuboid`, `Solid::ball`, `Solid::capsule` | Formes simples, les plus rapides |
| `Solid::of(&model)`, `engine.load_solid` | Forme tirée des points du modèle |
| `Solid::ground` | Sol sans limites, donné par une hauteur |
| `solid.sensor()` | Détecte sans arrêter |

```rust
use dot_engine::prelude::*;

const RUN: f32 = 5.0;

fn hero() -> Object {
    Object::default().named("héros").walker(Walker::default())
}

fn drive(engine: &mut Engine, hero: ObjectId) {
    let wish = engine.input.direction();
    let wants_jump = engine.input.pressed(Key::Space);
    if let Some(walker) = &mut engine.world[hero].walker {
        walker.wish = Vec3::new(wish.x, 0.0, -wish.y) * RUN;
        if wants_jump {
            walker.jump(1.2);
        }
    }
}

fn shot(engine: &mut Engine, from: DVec3, toward: Vec3) {
    let hit = engine.world.raycast(from, toward, 100.0, &Filter::default());
    if let Some(hit) = hit
        && let Some(target) = hit.object
    {
        engine.world.push(target, hit.point, toward * 20.0);
    }
}
```

Le personnage monte les marches, glisse le long des murs, suit les plateformes et pousse les caisses. `walker.jump` prend la hauteur du saut, et ne fait rien si les pieds ne touchent pas le sol.

`world.space.shocks()` liste les chocs du dernier pas, avec leur force : de quoi faire un bruit, de la poussière ou des dégâts. `world.space.touching` liste ce qui se trouve dans une boule.

## Lumière

Tout est calculé à chaque image, rien n'est à préparer.

```rust
use dot_engine::prelude::*;

fn evening(engine: &mut Engine, lantern: ObjectId) {
    let sun = &mut engine.environment.sun;
    sun.direction = Vec3::new(0.8, 0.15, 0.3);
    engine.environment.fog.density = 0.01;
    engine.world[lantern].lamp = Some(Lamp {
        color: Vec3::new(1.0, 0.7, 0.4),
        intensity: 6.0,
        reach: 9.0,
        ..Lamp::default()
    });
}
```

`sun.direction` pointe vers le soleil. Une matière dont `emission` est positive brille et bave autour d'elle, mais seules les lampes éclairent les objets voisins. Le ciel, la nuit et le vent sont décrits dans [Créer un paysage](PAYSAGES.md#ciel-jour-et-nuit).

## Particules

```rust
use dot_engine::prelude::*;

fn sparks(engine: &mut Engine) -> Result<EffectId, Failure> {
    let glow = Material { emission: 6.0, ..Material::new("étincelle") };
    let look = engine.renderer.add_look(&glow, Shape::Round, 1.0)?;
    Ok(engine.particles.add(Effect {
        look,
        life: [0.3, 0.9],
        speed: [2.0, 6.0],
        sizes: vec![0.05, 0.0],
        colors: vec![[255, 220, 140], [255, 90, 30]],
        ..Effect::default()
    }))
}
```

`engine.particles.burst(effect, place, 40)` en lance quarante d'un coup, `stream` en laisse couler en continu. Pour des points placés un par un, `engine.dots` est une liste libre, affichée telle quelle.

## Interface

L'interface se redessine à chaque image, depuis `frame`. Elle est faite de points, texte compris, et garde la même taille apparente sur tous les écrans.

```rust
use dot_engine::prelude::*;

fn draw(engine: &mut Engine, life: f32) {
    let hud = &mut engine.hud;
    let corner = hud.at(Anchor::BottomLeft, 12.0);
    let back = [20, 24, 32, 200];
    hud.bar(corner - Vec2::Y * 8.0, Vec2::new(90.0, 8.0), life, [220, 60, 70, 255], back);
    let centre = hud.at(Anchor::Centre, 0.0);
    if hud.button(&engine.input, centre, 110.0, "Quitter") {
        engine.window.close();
    }
}
```

`text_model` écrit un texte en points dans le monde, pour une pancarte.

## Son

```rust,no_run
use dot_engine::prelude::*;

fn ring(engine: &mut Engine, bell: ObjectId) -> Result<(), Failure> {
    let music = engine.load_sound("theme.wav")?;
    engine.audio.play(Play::new(&music).looped().on(Bus::Music).volume(0.5));

    let strike = engine.load_sound("cloche.wav")?;
    engine.play_on(bell, Play::new(&strike).at(DVec3::ZERO).reach(4.0, 80.0));
    engine.audio.room = Room::HALL;
    Ok(())
}
```

Les fichiers sont au format WAV. Un son placé faiblit avec la distance, passe d'une oreille à l'autre et change de hauteur quand il s'approche vite. `Synth` fabrique des bruitages sans fichier : `Synth::jump()`, `chime()`, `explosion()`, ou une recette à soi.

Les sons se rangent en quatre familles, `Effects`, `Ambience`, `Music` et `Interface`, dont le volume se règle avec `audio.set_volume`. Sans haut-parleurs, le jeu continue en silence.

## Jeu en 2D

Le même moteur, regardé à plat. Le jeu se passe dans le plan XY, et Z sert à ranger les plans du plus loin au plus proche.

```rust
use dot_engine::prelude::*;

fn view(engine: &mut Engine, hero: Vec2) {
    engine.camera = Camera::flat(hero, 12.0);
}

fn crate_body() -> Body {
    Body { is_flat: true, ..Body::with_mass(8.0) }
}
```

`12.0` est la hauteur visible. Un corps `is_flat` reste dans son plan et ne tourne que dans l'image. Les lampes, les ombres et les particules marchent comme en 3D. La démo `luciole` est un jeu de plateforme complet :

```sh
cargo run --release -p dot-engine --example luciole
```

## Essayer sans fenêtre

`Headless` joue le même jeu sans l'afficher : pour un test automatique ou une capture.

```rust,no_run
use dot_engine::prelude::*;

fn check<G: Game>() -> Result<(), Failure> {
    let mut play = Headless::<G>::start(Config::default())?;
    play.engine.input.press(Key::ArrowRight);
    play.play(2.0);
    play.shoot()?.save("essai.png")?;
    Ok(())
}
```

`play.game` donne accès à l'état du jeu, à comparer à ce qu'on attend. Le résultat ne dépend pas de la vitesse de la machine.

## Tenir la cadence

Il n'y a ni niveau de détail à fabriquer, ni nombre de points à respecter. Dans une fenêtre, le moteur vise 13 ms de calcul par image : quand la scène est trop lourde pour la carte graphique, les points s'écartent et grossissent un peu, puis se resserrent dès qu'il reste de la marge.

| Réglage de `Config` | Effet |
| --- | --- |
| `gpu_budget` | Temps visé par image, en millisecondes. 6 pour un écran à 144 Hz, 0 pour ne jamais écarter les points. |
| `settings.spacing` | Écart entre deux points, en pixels. À 1.5, l'image est moins fine et bien plus rapide. |
| `settings.shadow_distance` | Portée des ombres, en mètres. |
| `rate` | Pas de jeu par seconde. |

`engine.renderer.stats()` rend le nombre de points dessinés et le temps de chaque étape.
