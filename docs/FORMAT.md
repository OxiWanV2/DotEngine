# Format DOTM

Version 1. Extension `.dotm`.

DOTM est l'unique format de modèle de DotEngine : l'éditeur l'écrit, le moteur le lit, sans export ni conversion. L'implémentation de référence est la crate [`dot-format`](../crates/dot-format).

Pendant l'Early Access, une nouvelle version du format peut remplacer la précédente sans compatibilité ascendante.

## Conventions

- Tous les nombres sont en petit-boutiste. `f32` est un flottant IEEE 754 simple précision.
- `nom` désigne un `u8` de longueur suivi de ce nombre d'octets UTF-8, entre 1 et 255, sans caractère de contrôle.
- `texte` désigne un `u32` de longueur suivi de ce nombre d'octets UTF-8.
- Les sommes de contrôle sont des CRC-32 (IEEE).

## Structure du fichier

| Position | Taille | Contenu |
| --- | --- | --- |
| 0 | 32 | En-tête |
| 32 | 24 × n | Table des blocs |
| ... | ... | Blocs, dans l'ordre de la table, sans espace entre eux |

### En-tête

| Position | Type | Champ |
| --- | --- | --- |
| 0 | `[u8; 4]` | `DOTM` |
| 4 | `u16` | Version |
| 6 | `u16` | Réservé, nul |
| 8 | `u32` | Nombre de blocs, 64 au plus |
| 12 | `u32` | Réservé, nul |
| 16 | `u64` | Taille totale du fichier |
| 24 | `u32` | Réservé, nul |
| 28 | `u32` | CRC des octets 0 à 27 suivis de la table des blocs |

### Entrée de la table

| Position | Type | Champ |
| --- | --- | --- |
| 0 | `[u8; 4]` | Nom du bloc, quatre lettres ASCII |
| 4 | `u32` | CRC du contenu |
| 8 | `u64` | Position dans le fichier |
| 16 | `u64` | Taille |

Un bloc apparaît au plus une fois. Un lecteur refuse un bloc inconnu dont le nom commence par une majuscule, et ignore ceux qui commencent par une minuscule.

## Blocs

| Bloc | Présence | Contenu |
| --- | --- | --- |
| `META` | Facultatif | Métadonnées |
| `GRUP` | Obligatoire | Groupes |
| `MATL` | Obligatoire | Matières |
| `SHAP` | Facultatif | Polices propres au modèle |
| `CLIP` | Facultatif | Animations |
| `GRID` | Facultatif | Grille du mode voxel |
| `TREE` | Facultatif | Hiérarchie de niveaux de détail |
| `DOTS` | Obligatoire | Points |

### DOTS

Une suite d'enregistrements de 28 octets.

| Position | Type | Champ |
| --- | --- | --- |
| 0 | `[f32; 3]` | Position, chaque coordonnée dans ±10⁷ |
| 12 | `f32` | Diamètre, strictement positif, 10⁵ au plus |
| 16 | `[u8; 4]` | Couleur sRVB et opacité |
| 20 | `[i16; 2]` | Normale en projection octaédrique, ou `(-32768, -32768)` sans normale |
| 24 | `u8` | Police |
| 25 | `u8` | Matière |
| 26 | `u16` | Groupe |

Les polices 0 à 9 sont intégrées : rond, carré, losange, anneau, triangle, plus, étoile, hexagone, doux, cube. Les polices 32 à 255 désignent, dans l'ordre, celles du bloc `SHAP`. Les autres valeurs sont réservées.

### META

`u16` de nombre, puis pour chaque entrée : `nom` de la clé, `texte` de la valeur.

### GRUP

`u16` de nombre, puis pour chaque groupe : `nom`, `u16` parent (65535 sans parent), `u8` visible, `[f32; 3]` pivot, `[f32; 3]` translation, `[f32; 4]` rotation en quaternion `x, y, z, w`, `f32` échelle.

Le parent d'un groupe le précède toujours, ce qui interdit les cycles.

Les points sont enregistrés dans le repère du modèle. Un point `p` du groupe s'affiche en `pivot + translation + rotation × échelle × (p - pivot)`, puis subit la transformation du parent.

### MATL

`u16` de nombre, 256 au plus, puis pour chaque matière :

| Type | Champ |
| --- | --- |
| `nom` | Nom |
| `f32` × 4 | Rugosité, métal, émission, translucidité |
| `f32` | Amplitude du mouvement |
| `u8` | Orientation : 0 posé sur la surface, 1 face à la caméra, 2 debout |
| `u8` | Mouvement : 0 immobile, 1 balancement, 2 vague |
| `u8` | Bit 0 : éclairé. Bit 1 : surface fermée |
| `texte` | Règle de la matière, vide s'il n'y en a pas |

### SHAP

`u16` de nombre, puis pour chaque police : `nom` et champ de distance signé de 64 × 64 octets, ligne par ligne depuis le haut. La valeur 128 marque le contour, les valeurs supérieures l'intérieur. Une unité vaut 1/255 de la demi-largeur du point.

Le fichier de police d'origine n'est jamais embarqué : seul le champ de distance l'est.

### CLIP

`u16` de nombre, puis pour chaque animation : `nom`, `f32` durée, `u8` bouclée, `u16` nombre de pistes. Pour chaque piste : `u16` groupe, `u8` canal (0 translation, 1 rotation, 2 échelle), `u8` interpolation (0 palier, 1 linéaire, 2 lissée), `u32` nombre de clés. Pour chaque clé : `f32` instant et `[f32; 4]` valeur. Les instants sont strictement croissants.

Une valeur remplace le réglage correspondant du groupe. L'interpolation lissée suit `t² × (3 - 2t)` entre deux clés, les rotations sont interpolées sur la sphère.

### GRID

`[f32; 3]` origine et `f32` taille d'une case.

### TREE

Un octree additif : les points d'un nœud complètent ceux de ses ancêtres. Afficher un modèle de loin revient à s'arrêter tôt dans l'arbre.

`u32` nombre de racines, `u32` nombre de nœuds, puis pour chaque nœud 112 octets :

| Type | Champ |
| --- | --- |
| `[f32; 3]` | Coin inférieur du cube |
| `f32` | Côté du cube |
| `u32` | Premier point |
| `u32` | Nombre de points |
| `u32` | Premier enfant |
| `u8` | Nombre d'enfants, 8 au plus |
| `u8` | Niveau |
| `u16` | Groupe |
| `f32` | Espacement des premiers points du nœud |
| `f32` | Octaves d'espacement par palier |
| `f32` | Espacement une fois tout le sous-arbre affiché |
| `[u32; 16]` | Nombre de points cumulé à la fin de chaque palier |
| `u32` | CRC des points du nœud |

Les nœuds sont rangés en largeur : les racines, puis chaque fratrie d'un seul tenant. Leurs points se suivent dans `DOTS`, dans le même ordre. Un nœud se charge donc seul, par un accès direct au fichier.

## Règles de lecture

Un fichier est une entrée non fiable. Un lecteur conforme :

1. vérifie l'en-tête, la table et leur CRC avant toute autre lecture ;
2. refuse un fichier dont les blocs ne se touchent pas ou qui contient des données après le dernier ;
3. n'alloue jamais de mémoire d'après une taille déclarée sans l'avoir comparée à la taille réelle du fichier ;
4. applique des limites configurables au nombre de points, de groupes, de nœuds, de clés et à la longueur des textes ;
5. refuse toute valeur non finie ou hors limites, et tout indice qui ne désigne rien ;
6. refuse le fichier entier à la première anomalie.
