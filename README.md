<div align="center">

# DotEngine

**Le moteur de jeu 2D et 3D où tout est fait de points.**

![Statut : Early Access](https://img.shields.io/badge/statut-Early%20Access-orange)
[![Vérifications](https://github.com/OxiWanV2/DotEngine/actions/workflows/verifications.yml/badge.svg)](https://github.com/OxiWanV2/DotEngine/actions/workflows/verifications.yml)
![Rust 1.95 ou plus](https://img.shields.io/badge/Rust-1.95%2B-lightgrey)
![Licence : MIT](https://img.shields.io/badge/licence-MIT-blue)
![Contributions bienvenues](https://img.shields.io/badge/contributions-bienvenues-brightgreen)

[Présentation](#présentation) ·
[Démarrer](#démarrer) ·
[Le rendu](#le-rendu) ·
[Les matières](#les-matières) ·
[Fonctionnalités](#fonctionnalités) ·
[Performances](#performances) ·
[Documentation](#documentation) ·
[FAQ](#faq) ·
[Contribuer](#contribuer)

![Une vallée : lac, forêt et montagnes enneigées, entièrement en points](docs/images/vallee.jpg)

| Physique et matières | Monde en blocs | Jeu en 2D |
| --- | --- | --- |
| ![Une cour pavée, des caisses et des dominos](docs/images/cour.jpg) | ![Une maison de bois au bout d'un ponton](docs/images/blocs.jpg) | ![Un jeu de plateforme de nuit](docs/images/luciole.jpg) |

</div>

> [!WARNING]
> DotEngine est en **Early Access**. Le moteur, l'éditeur et les démos fonctionnent, mais l'API et le format de fichier peuvent encore changer sans préavis.

## Présentation

DotEngine est un moteur de jeu qui ne connaît qu'une seule primitive : **le point**.

Pas de triangles, pas de maillages, pas d'images plaquées sur des surfaces. Un personnage, un décor, une interface ou un effet sont faits de la même matière : des points, par millions quand la scène le demande.

Chaque point porte cinq propriétés :

| Propriété | Rôle |
| --- | --- |
| Position | Où il se trouve, en 2D ou en 3D |
| Taille | Son diamètre |
| Couleur | Sa teinte et sa transparence |
| Police | La forme avec laquelle il est dessiné |
| Matière | Sa réaction à la lumière : orientation, rugosité, éclat |

Le projet réunit trois briques qui parlent le même langage :

```mermaid
flowchart LR
    E["Éditeur de modèles"] -->|écrit| F[("Fichier de modèle")]
    F -->|lit| M["Moteur DotEngine"]
    M --> R["Rendu 2D et 3D en points"]
```

- **Le moteur** affiche, éclaire et anime les points, en 2D comme en 3D.
- **L'éditeur de modèles**, dans l'esprit de Blockbench, sert à concevoir les modèles point par point.
- **Le format de fichier** est commun aux deux : ce que l'éditeur enregistre, le moteur le charge tel quel. Aucun export, aucune conversion.

## Démarrer

Aucune version n'est encore publiée : tout se compile depuis les sources, avec [Rust](https://rustup.rs) 1.95 ou plus récent et une carte graphique compatible Vulkan, Direct3D 12 ou Metal.

Sous Linux, il faut aussi les en-têtes d'ALSA et d'udev :

```sh
sudo apt install libasound2-dev libudev-dev pkg-config        # Debian, Ubuntu
sudo dnf install alsa-lib-devel systemd-devel pkgconf         # Fedora
```

Puis :

```sh
git clone https://github.com/OxiWanV2/DotEngine
cd DotEngine
cargo run --release -p dot-engine --example cour
```

| Démo | Ce qu'elle montre | Option |
| --- | --- | --- |
| Cour | Vue à la première personne, caisses à lancer, dominos, matières en relief | `--example cour` |
| Vallée | Paysage sans bords, forêt, lac, vent, jour et nuit | `--example vallee` |
| Blocs | Monde en blocs à creuser et à bâtir, sauvegardé d'une partie à l'autre | `--example blocs` |
| Luciole | Jeu de plateforme en 2D, complet du début à la fin | `--example luciole` |

L'éditeur et l'outil en ligne de commande :

```sh
cargo run --release -p dot-editor
cargo run --release -p dot-cli -- help
```

![L'éditeur de modèles, avec un arbre ouvert](docs/images/editeur.jpg)

Pour écrire son propre jeu, le guide [Créer un jeu](docs/JEU.md) part d'un premier programme de soixante-dix lignes.

## Pourquoi des points

Un moteur classique fait vivre plusieurs mondes en parallèle : maillages, UV, textures, matériaux, niveaux de détail. DotEngine fait le pari inverse : une seule primitive, optimisée à fond.

| | Moteur classique | DotEngine |
| --- | --- | --- |
| Primitive | Triangle | Point |
| Un modèle, c'est | Un maillage, des UV, des textures, des matériaux | Une liste de points |
| Le détail vient de | La résolution du maillage et des textures | La quantité de points |
| Niveau de détail | Des maillages simplifiés à produire | Afficher moins de points |
| Création | Modeleur, dépliage UV, peinture de textures | Un seul éditeur de points |
| 2D et 3D | Souvent deux pipelines distincts | Le même rendu |

Ce choix donne aussi une identité visuelle immédiatement reconnaissable : un jeu DotEngine ne ressemble à aucun autre.

## Le rendu

Le moteur affiche des environnements vastes sans que la personne qui les crée ait à se soucier de la technique. Le rendu repose sur quatre piliers.

| Pilier | Ce qu'il apporte |
| --- | --- |
| Une hiérarchie de points | Le niveau de détail est automatique et continu : le moteur affiche environ un point par pixel, à toutes les distances. |
| Une lumière calculée par pixel | Le coût de l'éclairage ne dépend plus du nombre de points. |
| Des matières génératives | Le détail de surface est produit à la demande : il n'a pas de résolution. |
| Une image stable | Ni trous quand la caméra s'approche, ni scintillement quand elle s'éloigne. |

Un point vit dans deux régimes, et le moteur passe de l'un à l'autre sans rupture :

- **visible**, quand il occupe plusieurs pixels : on distingue sa police, c'est la signature de DotEngine ;
- **fondu**, quand il occupe un pixel ou moins : il se mêle à ses voisins pour former une surface continue.

L'architecture complète est décrite dans [docs/RENDU.md](docs/RENDU.md).

## Les matières

Dans DotEngine, une « texture » n'est pas une image. C'est une **matière** : une règle qui décrit comment une surface se couvre de points.

| Une matière règle | Exemple |
| --- | --- |
| La répartition | Densité, motif régulier ou aléatoire, alignement sur des lignes |
| La variation | Palette de couleurs, tailles, mélange de polices |
| Le relief | Les points se déplacent réellement, ce n'est pas une illusion d'éclairage |
| Les couches | De la mousse sur la pierre, de la neige selon la pente ou l'altitude |

Près de la caméra, le moteur génère les points de détail à partir de la règle. Au loin, il ne garde que l'essentiel. Une matière n'a donc ni résolution ni limite de zoom, et elle pèse quelques octets au lieu de plusieurs mégaoctets d'image.

Les matières se peignent dans l'éditeur ou s'appliquent par règle, écrite en quelques lignes : voir [Écrire une matière](docs/MATIERES.md). Seize sont fournies. Les modèles existants ne sont pas perdus : des importeurs convertissent maillages texturés, images, nuages de points et cartes de hauteur.

## Mode grille

Un voxel n'est qu'un point contraint : posé sur une grille, de taille fixe, avec une police en forme de cube. DotEngine en fait un **mode du point**, pas un second moteur.

- Les collisions, le terrain destructible et la construction deviennent simples.
- Les positions se déduisent de la grille, la mémoire utilisée chute.
- Un même jeu peut être entièrement voxel, entièrement en points libres, ou mélanger les deux dans la même scène.

## Sans contrainte pour le créateur

| Contrainte habituelle | Ce que DotEngine prend en charge |
| --- | --- |
| Fabriquer des niveaux de détail | La hiérarchie est construite à l'import |
| Respecter un budget de points | Le budget par image s'ajuste au matériel et à la fluidité visée |
| Découper un grand monde | Paysages et blocs se fabriquent autour de la caméra, en tâche de fond |
| Choisir une résolution de texture | Le détail est généré à la demande |
| Trier les objets transparents | La transparence ne dépend pas de l'ordre d'affichage |
| Précalculer la lumière | L'éclairage est entièrement dynamique |
| Subir les effets fournis | Les matières sont programmables |

## Principes de conception

- **Tout est point.** Une fonctionnalité qui demande une autre primitive de rendu sort du périmètre.
- **Aucune contrainte technique pour le créateur.** Ce qui peut être automatisé l'est : niveaux de détail, budget, chargement, comblement des trous.
- **La performance se mesure.** L'objectif est d'afficher de très grandes quantités de points avec des performances comparables à celles de Godot. Chaque annonce s'accompagne d'une mesure que chacun peut refaire.
- **La sécurité prime.** Un fichier de modèle est une entrée non fiable : il est validé avant d'être utilisé. Entre une solution rapide et une solution sûre, on choisit la sûre.
- **Un seul format.** L'éditeur et le moteur lisent et écrivent le même fichier.

### Ce que DotEngine n'est pas

- Un moteur généraliste : il ne cherche pas à remplacer Godot, Unity ou Unreal.
- Un moteur hybride : il n'y aura pas de rendu de triangles « en complément ».

## Fonctionnalités

| Domaine | Fonctionnalité | État |
| --- | --- | --- |
| Image | Points posés sur la surface, debout ou face à la caméra | Disponible |
| Image | Comblement des trous, stabilité d'une image à l'autre | Disponible |
| Échelle | Hiérarchie de points, niveau de détail continu, culling | Disponible |
| Échelle | 12 octets par point en mémoire, instanciation, budget automatique | Disponible |
| Échelle | Chargement morceau par morceau d'un seul modèle géant | Prévu |
| Lumière | Éclairage par pixel, ombres, occlusion ambiante, lampes, nuit | Disponible |
| Lumière | Transparence sans tri, halo, brouillard, étalonnage | Disponible |
| Lumière | Profondeur de champ | Prévu |
| Lumière | Illumination globale par points | Exploratoire |
| Matières | Règles de répartition, de variation, de relief et de couches | Disponible |
| Matières | Détail généré à la demande, de près | Disponible |
| Monde | Terrain sans bords, végétation, vent, eau, nuages, particules | Disponible |
| Monde | Mode grille : monde en blocs, à creuser et à bâtir | Disponible |
| Format | Format de modèle unique, versionné, validé à la lecture | Disponible |
| Éditeur | Placer, sculpter, peindre, effacer et grouper des points | Disponible |
| Éditeur | Matières et animations | Disponible |
| Import | glTF, OBJ, PLY, XYZ, VOX, images, cartes de hauteur | Disponible |
| Runtime | Scène, caméra, clavier, souris, manette, interface | Disponible |
| Runtime | Animation, collisions, corps solides, personnages | Disponible |
| Runtime | Son dans l'espace, écho, bruitages fabriqués | Disponible |

« Disponible » veut dire présent et testé, pas figé. « Exploratoire » désigne une brique dont la faisabilité reste à démontrer par un prototype.

## Performances

Une foule d'objets de 750 000 points chacun, posés sur un sol, avec l'éclairage complet, les ombres et le lissage, en 1920 x 1080 sur une GeForce RTX 3070 Ti :

| Objets | Points en scène | Points affichés | Calcul GPU | Images par seconde |
| --- | --- | --- | --- | --- |
| 100 | 75 millions | 1,1 million | 3,4 ms | 204 |
| 1 000 | 751 millions | 2,6 millions | 4,7 ms | 150 |
| 10 000 | 7,5 milliards | 4,5 millions | 6,2 ms | 115 |
| 50 000 | 37,5 milliards | 6,0 millions | 7,1 ms | 90 |

Les objets partagent les points de trois modèles : c'est l'usage normal d'une forêt ou d'une ville. La mesure se refait sur toute machine avec `cargo run --release -p dot-cli -- bench`.

Aucune comparaison chiffrée avec Godot n'a encore été faite.

## État du projet

| | |
| --- | --- |
| Statut | Early Access |
| Version en cours | `0.1.0-ea.1`, pas encore publiée |
| Systèmes | Linux, où tout est essayé. Windows et macOS : le code compile, il reste à l'éprouver. |
| Stabilité de l'API | Aucune garantie avant la version 1.0 |
| Stabilité du format | Aucune garantie avant la version 1.0 |

Pendant l'Early Access :

- les versions sont numérotées `0.x.y-ea.n` ;
- une mise à jour peut casser la compatibilité, y compris celle des fichiers de modèles ;
- chaque changement visible est consigné dans le [journal des modifications](CHANGELOG.md).

## Documentation

| Guide | Contenu |
| --- | --- |
| [Créer un jeu](docs/JEU.md) | Premier programme, objets, physique, son, 2D |
| [Créer un paysage](docs/PAYSAGES.md) | Relief, herbe, arbres, eau, vent, ciel |
| [Créer un monde en blocs](docs/BLOCS.md) | Sortes de blocs, générateur, sauvegarde |
| [Écrire une matière](docs/MATIERES.md) | Le langage des règles et les matières fournies |
| [L'éditeur](docs/EDITEUR.md) | Outils, groupes, animations |
| [L'outil en ligne de commande](docs/OUTIL.md) | Convertir, inspecter, montrer, mesurer |
| [Le format DOTM](docs/FORMAT.md) | Structure du fichier et règles de lecture |
| [Architecture du rendu](docs/RENDU.md) | Comment une image est fabriquée |

Ce qui reste à faire est dans la [feuille de route](ROADMAP.md).

## FAQ

<details>
<summary><strong>Qu'est-ce que la « police » d'un point ?</strong></summary>

C'est la forme avec laquelle le point est dessiné. Comme un même caractère change d'allure d'une police d'écriture à l'autre, un même point peut être rond, carré ou prendre n'importe quel autre dessin, sans changer de position, de taille ni de couleur.

</details>

<details>
<summary><strong>Comment obtenir une belle surface sans image de texture ?</strong></summary>

Avec une matière : une règle qui répartit les points, fait varier leurs couleurs, leurs tailles et leurs polices, et leur donne du relief. Le moteur génère le détail quand la caméra s'approche. Voir [Les matières](#les-matières).

</details>

<details>
<summary><strong>Peut-on faire un jeu voxel ?</strong></summary>

Oui. Le mode grille traite le voxel comme un point posé sur une grille, avec une police en forme de cube. Voir [Mode grille](#mode-grille).

</details>

<details>
<summary><strong>Puis-je réutiliser mes modèles 3D existants ?</strong></summary>

Oui. `dotengine convert maison.glb` les transforme en points, avec leurs textures, leurs pièces et leurs animations. Sont lus : glTF, GLB, OBJ, PLY, XYZ, VOX, PNG et JPEG. Voir [L'outil en ligne de commande](docs/OUTIL.md).

</details>

<details>
<summary><strong>Pourquoi ne pas simplement utiliser Godot ?</strong></summary>

Godot est un excellent moteur généraliste, construit autour du triangle. DotEngine ne cherche pas à le remplacer : il vise les jeux pensés entièrement en points, avec un rendu et des outils conçus pour cette seule primitive.

</details>

<details>
<summary><strong>Peut-on faire un jeu avec DotEngine aujourd'hui ?</strong></summary>

Oui, pour essayer : la démo Luciole est un jeu de plateforme complet, et le guide [Créer un jeu](docs/JEU.md) montre comment commencer. Attendez-vous à devoir reprendre votre code d'une version à l'autre.

</details>

<details>
<summary><strong>Quelles plateformes seront prises en charge ?</strong></summary>

Linux, Windows et macOS, sur PC. Le développement et les essais se font sous Linux ; ailleurs, le code compile mais personne ne l'a encore éprouvé. Les retours sont les bienvenus.

</details>

## Contribuer

Les contributions sont les bienvenues, y compris sans écrire de code : idées, retours, essais sur d'autres machines.

- Lisez [CONTRIBUTING.md](CONTRIBUTING.md) avant de proposer un changement.
- Ouvrez une issue avant tout travail important, pour valider la direction.

## Sécurité

Ne signalez jamais une faille dans une issue publique. La marche à suivre est décrite dans [SECURITY.md](SECURITY.md).

## Licence

DotEngine est distribué sous licence [MIT](LICENSE).
