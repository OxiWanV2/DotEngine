<div align="center">

# DotEngine

**Le moteur de jeu 2D et 3D où tout est fait de points.**

![Statut : Early Access](https://img.shields.io/badge/statut-Early%20Access-orange)
![Phase : cadrage](https://img.shields.io/badge/phase-cadrage-lightgrey)
![Licence : MIT](https://img.shields.io/badge/licence-MIT-blue)
![Contributions bienvenues](https://img.shields.io/badge/contributions-bienvenues-brightgreen)

[Présentation](#présentation) ·
[Fonctionnalités](#fonctionnalités) ·
[État du projet](#état-du-projet) ·
[Feuille de route](#feuille-de-route) ·
[FAQ](#faq) ·
[Contribuer](#contribuer)

</div>

> [!WARNING]
> DotEngine est en **Early Access**, en phase de cadrage. Il n'existe pas encore de version utilisable. L'API et le format de fichier peuvent changer sans préavis.

## Présentation

DotEngine est un moteur de jeu qui ne connaît qu'une seule primitive : **le point**.

Pas de triangles, pas de maillages, pas de textures. Un personnage, un décor, une interface ou un effet sont tous faits de la même matière : des points, en très grande quantité quand la scène le demande.

Chaque point porte quatre propriétés :

| Propriété | Rôle |
| --- | --- |
| Position | Où se trouve le point, en 2D ou en 3D |
| Taille | Son diamètre |
| Couleur | Sa teinte et sa transparence |
| Police | La forme avec laquelle il est dessiné |

Le projet réunit trois briques qui parlent le même langage :

```mermaid
flowchart LR
    E["Éditeur de modèles"] -->|écrit| F[("Fichier de modèle")]
    F -->|lit| M["Moteur DotEngine"]
    M --> R["Rendu 2D et 3D en points"]
```

- **Le moteur** affiche et anime les points, en 2D comme en 3D.
- **L'éditeur de modèles**, dans l'esprit de Blockbench, sert à concevoir les modèles point par point.
- **Le format de fichier** est commun aux deux : ce que l'éditeur enregistre, le moteur le charge tel quel. Aucun export, aucune conversion.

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

## Principes de conception

- **Tout est point.** Une fonctionnalité qui demande une autre primitive de rendu sort du périmètre.
- **La performance se mesure.** L'objectif est d'afficher de très grandes quantités de points avec des performances comparables à celles de Godot. Chaque annonce de performance sera accompagnée d'un banc de test reproductible.
- **La sécurité prime.** Un fichier de modèle est une entrée non fiable : il est validé avant d'être utilisé. Entre une solution rapide et une solution sûre, on choisit la sûre.
- **Un seul format.** L'éditeur et le moteur lisent et écrivent le même fichier.
- **Simple à prendre en main.** Une primitive, un format, un outil de création.

### Ce que DotEngine n'est pas

- Un moteur généraliste : il ne cherche pas à remplacer Godot, Unity ou Unreal.
- Un moteur voxel : un point n'est pas un cube aligné sur une grille. Sa position, sa taille et sa forme sont libres.
- Un moteur hybride : il n'y aura pas de rendu de triangles « en complément ».

## Fonctionnalités

Rien n'est encore livré. Le tableau donne le périmètre visé pour la sortie d'Early Access.

| Domaine | Fonctionnalité | État |
| --- | --- | --- |
| Rendu | Points en 2D et en 3D avec le même rendu | Prévu |
| Rendu | Taille, couleur et police par point | Prévu |
| Rendu | Grandes scènes : culling et niveaux de détail | Prévu |
| Format | Format de modèle unique, versionné, validé à la lecture | En cadrage |
| Éditeur | Placer, peindre et effacer des points | Prévu |
| Éditeur | Groupes, annuler et rétablir | Prévu |
| Runtime | Scène, caméra, entrées, boucle de jeu | Prévu |
| Runtime | Animation par groupes, collisions, audio | Prévu |
| Outils | Ligne de commande : inspection, validation, conversion | Prévu |

## État du projet

| | |
| --- | --- |
| Statut | Early Access |
| Phase en cours | Cadrage : choix techniques et spécification du format |
| Dernière version | Aucune |
| Stabilité de l'API | Aucune garantie avant la version 1.0 |
| Stabilité du format | Aucune garantie avant la version 1.0 |

Pendant l'Early Access :

- les versions sont numérotées `0.x.y-ea.n` ;
- une mise à jour peut casser la compatibilité, y compris celle des fichiers de modèles ;
- chaque changement visible est consigné dans le [journal des modifications](CHANGELOG.md).

## Démarrer

Il n'y a pas encore de version à télécharger ni de code à compiler. En attendant :

1. suivez le dépôt (**Watch** puis **Releases only**) pour être prévenu de la première version ;
2. lisez la [feuille de route](ROADMAP.md) pour savoir ce qui arrive et dans quel ordre ;
3. proposez vos idées ou vos besoins dans les issues : c'est pendant le cadrage qu'elles pèsent le plus.

## Feuille de route

| Phase | Contenu | État |
| --- | --- | --- |
| 0 - Cadrage | Choix techniques, spécification du format, prototype de rendu | En cours |
| 1 - Rendu | Points 2D et 3D, culling, niveaux de détail, banc de test | À venir |
| 2 - Format | Format v1 et outil en ligne de commande | À venir |
| 3 - Éditeur | Éditeur de modèles en points | À venir |
| 4 - Runtime | Scène, entrées, animation, collisions, audio | À venir |
| 1.0 | API et format de fichier stables, sortie d'Early Access | À venir |

Le détail se trouve dans [ROADMAP.md](ROADMAP.md).

## FAQ

<details>
<summary><strong>Qu'est-ce que la « police » d'un point ?</strong></summary>

C'est la forme avec laquelle le point est dessiné. Comme un même caractère change d'allure d'une police d'écriture à l'autre, un même point peut être rond, carré ou prendre n'importe quel autre dessin, sans changer de position, de taille ni de couleur.

</details>

<details>
<summary><strong>Quelle différence avec un moteur voxel ?</strong></summary>

Un voxel est un cube posé sur une grille régulière. Un point DotEngine est libre : il se place n'importe où, et sa taille, sa couleur et sa police lui sont propres.

</details>

<details>
<summary><strong>Pourquoi ne pas simplement utiliser Godot ?</strong></summary>

Godot est un excellent moteur généraliste, construit autour du triangle. DotEngine ne cherche pas à le remplacer : il vise les jeux pensés entièrement en points, avec un rendu et des outils conçus pour cette seule primitive.

</details>

<details>
<summary><strong>Peut-on faire un jeu avec DotEngine aujourd'hui ?</strong></summary>

Non. Le projet est en phase de cadrage et aucune version n'est publiée.

</details>

<details>
<summary><strong>Quelles plateformes seront prises en charge ?</strong></summary>

Les plateformes visées seront fixées pendant la phase de cadrage, en même temps que le langage et l'API graphique.

</details>

## Contribuer

Les contributions sont les bienvenues, y compris sans écrire de code : idées, retours, relectures de la feuille de route.

- Lisez [CONTRIBUTING.md](CONTRIBUTING.md) avant de proposer un changement.
- Ouvrez une issue avant tout travail important, pour valider la direction.

## Sécurité

Ne signalez jamais une faille dans une issue publique. La marche à suivre est décrite dans [SECURITY.md](SECURITY.md).

## Licence

DotEngine est distribué sous licence [MIT](LICENSE).
