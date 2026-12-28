# L'outil `dotengine`

L'outil en ligne de commande convertit, inspecte et montre des modèles sans ouvrir l'éditeur.

```sh
cargo run --release -p dot-cli -- help
```

Les exemples qui suivent écrivent simplement `dotengine`. `dotengine help <commande>` donne toutes les options.

## Convertir

```sh
dotengine convert maison.glb --dots 1000000 --ground
```

| Fichier | Ce qui est repris |
| --- | --- |
| glTF, GLB | Couleurs, rugosité, métal, lumière émise, cartes de normales, découpe par transparence, pièces, squelettes et animations |
| OBJ, MTL | Couleurs, images, objets et groupes |
| PLY | Maillages, nuages de points, et captures « Gaussian splatting » (en points doux) |
| XYZ, CSV | Position, puis couleur et normale facultatives |
| VOX | Volumes de MagicaVoxel, leurs placements, leur palette et leurs matières |
| PNG, JPEG | Un point par pixel, pour un jeu en 2D |
| PNG, JPEG avec `--heights` | Terrain dont l'altitude suit la clarté de l'image (16 bits acceptés) |

Quelques repères :

- **Nombre de points.** `--dots` fixe un total, `--spacing` un écart en mètres. Le moteur n'affiche que les points utiles à l'écran : un modèle dense coûte de la mémoire, presque pas de temps d'affichage.
- **Orientation.** Un fichier couché vient d'un logiciel où Z monte : `--up z`. Une capture photographique est souvent à l'envers : `--up -y`.
- **Matières.** `--rule brique` couvre tout le modèle, `--rule mur=brique` une seule matière. Une règle peut aussi venir d'un fichier. Voir [MATIERES.md](MATIERES.md).
- **Polices.** `--shape étoile` change la police de tous les points. Une image fonctionne aussi : `--shape coeur.png` prend sa partie opaque, ou ce qui est sombre si elle n'a pas de transparence.
- **Volumes.** `--hollow` retire les voxels enterrés d'un modèle que le jeu ne creuse pas.

Un squelette déforme un maillage en continu, alors qu'un point n'appartient qu'à un seul groupe : chaque point suit l'os qui pèse le plus. Les déformations de surface (« morph targets ») sont ignorées.

## Inspecter

```sh
dotengine info maison.dotm
dotengine check *.dotm
dotengine export maison.dotm -o maison.ply
```

`check` lit chaque fichier en entier et rend un code d'erreur si l'un d'eux est invalide, ce qui convient à une vérification automatique. `--untrusted` applique les limites prévues pour un fichier de provenance inconnue, à la lecture comme à la conversion.

## Montrer

```sh
dotengine render maison.dotm --floor --turn 45 --tilt 15 -o maison.png
dotengine render robot.glb --clip marche --time 0.4
```

`render` accepte directement tout ce que `convert` sait lire.

```sh
dotengine rules
dotengine rules show paves > allee.dotr
dotengine rules preview allee.dotr
```

`rules preview` montre une règle sur une sphère, un cube et un pilier, sans créer de modèle.

## Mesurer

```sh
cargo run --release -p dot-cli -- bench --passes
```

`bench` affiche une foule de plus en plus nombreuse avec l'éclairage complet et donne le temps de chaque image. Avec un nom de modèle, il répète ce modèle.
