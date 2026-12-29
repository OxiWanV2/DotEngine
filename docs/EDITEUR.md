# L'éditeur `dot-editor`

L'éditeur dessine, sculpte, habille et anime des modèles en points. Il lit et écrit le même format `.dotm` que le moteur : ce qui est enregistré ici s'affiche tel quel dans un jeu.

```sh
cargo run --release -p dot-editor
cargo run --release -p dot-editor -- maison.dotm
```

Un fichier peut aussi être déposé sur la fenêtre : un modèle s'ouvre, tout le reste (glTF, OBJ, PLY, XYZ, VOX, PNG, JPEG) s'importe dans le modèle en cours.

## Se déplacer

| Geste | Effet |
| --- | --- |
| Clic droit | Tourner autour du modèle |
| Clic du milieu, ou Maj + clic droit | Glisser la vue |
| Molette | Approcher, éloigner |
| `F` | Cadrer tout le modèle, ou la sélection |
| `1` à `6`, ou la boussole | Voir de face, de dos, de côté, de dessus, de dessous |
| `O` | Vue sans perspective |

`F1` donne tous les raccourcis.

## Les outils

| Outil | Touche | Usage |
| --- | --- | --- |
| Déplacer | `V` | Déplacer, tourner ou agrandir la sélection, ou le groupe actif s'il n'y en a pas |
| Sélectionner | `S` | Au pinceau, dans un rectangle, ou un groupe entier |
| Poser des points | `B` | Couvrir une surface, ou dessiner dans le vide sur le plan de travail |
| Cubes | `C` | Construire cube par cube, comme un jeu de construction |
| Volumes | `U` | Poser un pavé, une sphère, un cylindre, un cône, une capsule, un anneau ou un plan |
| Peindre | `P` | Changer la couleur, en mélangeant sur les bords |
| Changer la matière | `M` | Appliquer une matière, une police ou une taille |
| Sculpter | `R` | Gonfler, creuser, lisser ou aplatir |
| Gommer | `E` | Retirer des points |
| Pipette | `I` | Reprendre l'aspect d'un point. `Alt` la donne avec n'importe quel outil |

`Ctrl` inverse la plupart des outils : poser devient gommer, gonfler devient creuser. `Ctrl` + molette change la taille du pinceau. La symétrie répète chaque geste de l'autre côté des axes choisis.

Le pinceau ne double jamais les points déjà posés, et la sculpture ajoute d'elle-même ceux qui manquent quand une surface s'étire.

## Groupes

Un groupe est une pièce mobile : un bras, une porte, une roue. Chaque groupe suit son parent et tourne autour de son pivot.

- Un double clic le renomme, un glissement le range sous un autre.
- Le point à gauche de son nom le montre ou le cache.
- Les nouveaux points vont dans le groupe actif.

## Matières

Une matière règle la rugosité, le métal, la lumière émise et le mouvement (vent, eau) de ses points. « Ajouter » propose aussi celles de la bibliothèque : bois, brique, herbe, eau...

Le texte d'une règle s'applique dès qu'il est correct. Voir [MATIERES.md](MATIERES.md).

## Animations

`T` ouvre la bande du temps. Tant qu'elle est ouverte sur une animation, déplacer un groupe pose une clé à l'instant affiché au lieu de changer sa place de repos. `Espace` lance la lecture, `K` fige la pose du groupe, `Suppr` retire la clé choisie. Une clé se déplace en la tirant.

## Ne rien perdre

- L'annulation remonte sur 200 gestes, y compris les réglages et les groupes.
- Un fichier n'est remplacé qu'une fois le nouveau entièrement écrit.
- Une copie de secours est gardée chaque minute. Si l'éditeur s'arrête brutalement, il la propose au lancement suivant.
