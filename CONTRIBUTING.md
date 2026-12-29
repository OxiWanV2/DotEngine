# Contribuer à DotEngine

Merci de l'intérêt que vous portez au projet. DotEngine est en Early Access : les bases bougent encore beaucoup.

## Où aider

- Essayer les démos sur une autre machine, surtout sous Windows, macOS, ou avec une carte graphique AMD ou Intel, et raconter ce qui se passe.
- Prendre un point ouvert de la [feuille de route](ROADMAP.md).
- Proposer une matière, une plante ou un modèle d'exemple.
- Décrire un besoin concret de créateur : un type de jeu, un environnement, un outil qui manque.

## Avant de commencer

- Ouvrez une issue avant tout changement important, pour valider la direction.
- Une pull request traite un seul sujet.
- Les failles de sécurité ne passent jamais par une issue publique : voir [SECURITY.md](SECURITY.md).

## Règles du projet

- **Tout est point.** Une fonctionnalité qui introduit une autre primitive de rendu sort du périmètre.
- **Aucune contrainte technique pour le créateur.** Une fonctionnalité qui l'oblige à gérer un budget, un niveau de détail ou un découpage doit être repensée.
- **La sécurité prime.** Entre une solution rapide et une solution sûre, on choisit la sûre. Toute donnée venant d'un fichier ou du réseau est validée avant usage.
- **La performance se mesure.** Une annonce de gain s'accompagne d'une mesure reproductible.

## Travailler sur le code

Les bibliothèques à installer sont dans le [README](README.md#démarrer). Avant une pull request :

```sh
cargo fmt
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Les tests d'image ont besoin d'un pilote Vulkan. Sans carte graphique, celui de Mesa suffit (`mesa-vulkan-drivers`), en plus lent.

| Dossier | Contenu |
| --- | --- |
| `crates/dot-format` | Lecture et écriture des modèles |
| `crates/dot-core` | Hiérarchie, échantillonnage, compression, poses |
| `crates/dot-render` | Rendu et shaders |
| `crates/dot-material` | Langage des matières |
| `crates/dot-nature`, `crates/dot-voxel` | Paysages et mondes en blocs |
| `crates/dot-physics`, `crates/dot-audio` | Collisions et son |
| `crates/dot-engine` | Boucle de jeu, et les démos dans `examples` |
| `crates/dot-import`, `crates/dot-cli`, `crates/dot-editor` | Import, outil et éditeur |

## Règles de code

- Les noms du code sont en anglais. Les textes visibles, la documentation, les tests et les commits sont en français.
- Pas de code `unsafe`.
- **Peu de commentaires.** Un commentaire explique un « pourquoi » non évident. Il ne paraphrase pas le code.
- Un changement visible par les utilisateurs met à jour le [journal des modifications](CHANGELOG.md).

## Commits

- Un message court à l'impératif, puis le détail si nécessaire.
- Un commit ne mélange pas plusieurs sujets.

## Licence

En contribuant, vous acceptez que votre contribution soit distribuée sous licence [MIT](LICENSE).
