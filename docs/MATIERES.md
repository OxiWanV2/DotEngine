# Écrire une matière

Une matière décrit l'aspect d'une surface par une **règle** : quelques lignes de texte qui donnent, à chaque endroit, une couleur, un relief, une rugosité. Il n'y a pas d'image à peindre, à déplier ni à découper en résolutions.

Le moteur évalue la règle autant de fois que nécessaire. De loin, un point suffit. Quand la caméra s'approche, il en tire des centaines, chacun avec sa propre couleur et sa propre hauteur : le détail n'a pas de résolution.

## Sommaire

- [Premier exemple](#premier-exemple)
- [Écriture](#écriture)
- [Propriétés](#propriétés)
- [Entrées](#entrées)
- [Fonctions](#fonctions)
- [Couches](#couches)
- [Dessiner dans un point](#dessiner-dans-un-point)
- [Matières sur un cube](#matières-sur-un-cube)
- [Matières fournies](#matières-fournies)
- [Coût et limites](#coût-et-limites)
- [Depuis le code](#depuis-le-code)

## Premier exemple

```dotr
let grain = noise(p * 4, 4)

color = ramp(grain, #4a4640, #8d8577, #a59d8c)
height = 0.05 * grain
roughness = 0.9
```

`p` est la position sur la surface, en mètres. `noise(p * 4, 4)` donne un bruit dont les taches font à peu près vingt-cinq centimètres, avec quatre niveaux de finesse. `ramp` choisit une couleur entre trois teintes selon ce bruit, et `height` soulève la surface de cinq centimètres au plus.

## Écriture

Une règle est une suite d'instructions, une par ligne le plus souvent. Il y en a trois sortes.

| Instruction | Effet |
| --- | --- |
| `let nom = valeur` | Range une valeur intermédiaire. |
| `propriété = valeur` | Fixe une propriété de la surface. La dernière affectation l'emporte. |
| `layer masque { ... }` | Applique les instructions du bloc là où le masque vaut un. |

Une valeur est soit un nombre, soit un vecteur de trois nombres. Une couleur est un vecteur : elle s'écrit `#rrvvbb` ou `#rvb`. Un nombre combiné à un vecteur s'applique à ses trois composantes, et `.x`, `.y`, `.z` (ou `.r`, `.g`, `.b`) en extraient une.

Les opérations sont `+`, `-`, `*`, `/` et les parenthèses. Un commentaire commence par `//`.

Une propriété se relit comme une valeur, ce qui permet de la retoucher :

```dotr
color = ramp(noise(p * 3, 4), #6b4b2a, #a07a4c)
color = color * (0.8 + 0.4 * noise(p * 20, 2))
```

## Propriétés

| Propriété | Sens | Bornes | Par défaut |
| --- | --- | --- | --- |
| `color` | Couleur | 0 à 1 par composante | couleur du point posé |
| `height` | Déplacement le long de la normale, en mètres | -1000 à 1000 | 0 |
| `size` | Facteur appliqué à la taille du point | 0,05 à 8 | 1 |
| `density` | Chance que le point existe | 0 à 1 | 1 |
| `roughness` | Rugosité : 0 est un miroir, 1 est mat | 0 à 1 | celle de la matière |
| `metallic` | Aspect métallique | 0 à 1 | celui de la matière |
| `emission` | Lumière émise, en multiple de la couleur | 0 à 10 000 | celle de la matière |
| `translucency` | Part de lumière qui traverse, pour une feuille ou de la cire | 0 à 1 | celle de la matière |

Une valeur hors bornes est ramenée à la borne la plus proche.

## Entrées

| Entrée | Type | Sens |
| --- | --- | --- |
| `p` | vecteur | Position dans le modèle, en mètres |
| `n` | vecteur | Normale de la surface |
| `base` | vecteur | Couleur du point posé |
| `random` | nombre | Tirage entre 0 et 1, différent pour chaque point |
| `curvature` | nombre | Positive sur une arête, négative dans un creux |
| `slope` | nombre | 0 sur un sol plat, 1 sur un mur, 2 sous un plafond |
| `altitude` | nombre | Hauteur dans le modèle, égale à `p.y` |
| `piece` | nombre | Tirage entre 0 et 1, commun à tous les détails d'un même point posé |
| `spot` | vecteur | Place dans le point posé, de -1 à 1 selon `x` et `y` |
| `pi` | nombre | 3,14159 |

## Fonctions

### Motifs

| Fonction | Résultat |
| --- | --- |
| `noise(v)`, `noise(v, octaves)` | Bruit doux entre 0 et 1 |
| `ridges(v)`, `ridges(v, octaves)` | Crêtes : proche de 1 le long de lignes fines |
| `cells(v)` | Distance au centre de la cellule la plus proche |
| `edges(v)` | Écart à la frontière entre deux cellules : 0 sur la frontière |
| `patches(v)` | Tirage entre 0 et 1, constant dans chaque cellule |
| `warp(v, force)` | La position `v`, déformée par un bruit |
| `ramp(t, c1, c2, ...)` | Dégradé de deux à huit valeurs, parcouru quand `t` va de 0 à 1 |

Chaque octave ajoute un niveau de finesse. Leur nombre est écrit en toutes lettres dans la règle, de 1 à 8.

Multiplier la position resserre un motif : `noise(p * 10)` est dix fois plus fin que `noise(p)`.

### Calcul

| Fonction | Résultat |
| --- | --- |
| `mix(a, b, t)` | De `a` à `b` quand `t` va de 0 à 1 |
| `step(limite, x)` | 1 à partir de la limite, 0 avant |
| `smoothstep(a, b, x)` | Passage progressif de 0 à 1 entre `a` et `b`. `a` peut être plus grand que `b` |
| `clamp(x, bas, haut)`, `saturate(x)` | Ramène entre deux bornes, ou entre 0 et 1 |
| `min(a, b)`, `max(a, b)`, `abs(x)` | Minimum, maximum, valeur absolue |
| `floor(x)`, `fract(x)`, `mod(a, b)` | Partie entière, partie décimale, reste |
| `pow(a, b)`, `sqrt(x)`, `sin(x)`, `cos(x)` | Puissance, racine, sinus, cosinus en radians |
| `vec(x, y, z)` | Assemble un vecteur |
| `length(v)`, `distance(a, b)`, `dot(a, b)`, `normalize(v)` | Longueur, distance, produit scalaire, vecteur de longueur 1 |

Aucune opération n'échoue : diviser par zéro donne un très grand nombre, la racine d'un négatif vaut zéro.

## Couches

Une couche pose une matière sur une autre. Son masque va de 0 à 1, et ses instructions ne changent que les propriétés qu'elles citent.

```dotr
// Roche, avec de la neige sur les replats.
let grain = noise(p * 2, 5)
color = ramp(grain, #4a4640, #8d8577)
height = 0.08 * grain
roughness = 0.92

layer smoothstep(0.35, 0.2, slope + 0.2 * grain) {
    let powder = noise(p * 12, 2)
    color = mix(#dfe8f2, #ffffff, powder)
    height = height + 0.03 + 0.005 * powder
    roughness = 0.7
}
```

Un `let` écrit dans une couche n'existe que dans cette couche. Les couches s'empilent et s'imbriquent.

## Dessiner dans un point

`piece` et `spot` servent à donner une forme à chaque point posé, au lieu de couvrir une surface continue. Une feuille, une écaille ou un gravier se décrivent ainsi : le créateur pose un point, et sa forme apparaît quand on s'approche.

```dotr
// Chaque point posé devient une feuille, tournée au hasard.
let angle = 2 * pi * piece
let u = abs(spot.x * cos(angle) + spot.y * sin(angle))
let v = spot.y * cos(angle) - spot.x * sin(angle)

color = ramp(piece, #1f3d14, #5b8a2c, #8fb046)
density = step(u, 0.6 * (1 - v * v))
translucency = 0.6
```

`density` découpe la silhouette : là où elle vaut zéro, le point n'est pas dessiné.

## Matières sur un cube

Un point en forme de cube garde des faces planes et des arêtes droites. De près, chaque face est découpée en carrés égaux, seize par côté au départ (`Settings::cube_grain`), et la règle est évaluée au centre de chacun. `height` avance ou recule un carré, `density` le retire.

[BLOCS.md](BLOCS.md) montre comment en faire les textures d'un monde en blocs.

## Matières fournies

`bois`, `brique`, `ecorce`, `feuillage`, `glace`, `herbe`, `lave`, `marbre`, `metal`, `mousse`, `neige`, `paves`, `roche`, `sable`, `terre`, `tuiles`.

Leur texte se trouve dans [crates/dot-material/rules](../crates/dot-material/rules). Il se copie et se modifie comme n'importe quelle règle.

## Coût et limites

Une règle ne contient ni boucle ni saut : sa durée est connue d'avance. Elle ne peut donc ni bloquer le moteur ni lire autre chose que ses entrées, même si elle vient d'un modèle téléchargé.

| Limite | Valeur |
| --- | --- |
| Longueur du texte | 16 Kio |
| Coût | 500 |
| Instructions après compilation | 256 |

Une opération simple coûte 1, une octave de bruit 6, `warp` 18 et `cells`, `edges` ou `patches` 20. Une même expression écrite deux fois n'est calculée qu'une fois.

Une règle refusée indique la ligne et la colonne en cause :

```text
matière « mur », ligne 3, colonne 9 : « grian » est inconnu
```

Les détails sont calculés par le GPU quand la caméra s'approche, puis gardés d'une image à l'autre. Trois réglages du rendu les gouvernent : `detail` fixe leur écart à l'écran, `max_detail` leur nombre, `detail_budget` ce qui peut être calculé par image. Quand la place manque, les détails grossissent au lieu de disparaître.

Un relief très marqué sur une arête vive écarte les deux faces. Des normales adoucies le long de l'arête évitent ce défaut.

## Depuis le code

```rust
use dot_core::Primitive;
use dot_format::{Material, Model};

let sphere = Primitive::Sphere { radius: 1.0 };
let mut model = Model::from_dots(sphere.sample(0.02, [150, 150, 150, 255], 1));

// Une matière fournie...
model.materials[0] = dot_material::library::material("roche").ok_or("matière inconnue")?;

// ... ou la sienne.
model.materials[0] = Material {
    rule: Some("color = mix(#203040, #90a0b0, noise(p * 8, 3))".into()),
    ..Material::new("ardoise")
};
```

La règle est enregistrée dans le fichier `.dotm` avec le modèle (voir [FORMAT.md](FORMAT.md)). Elle s'applique à la même forme quel que soit l'espacement des points posés.
