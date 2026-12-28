<div align="center">

# DotEngine

**Le moteur de jeu 2D et 3D où tout est fait de points.**

![Statut : Early Access](https://img.shields.io/badge/statut-Early%20Access-orange)
![Phase : cadrage](https://img.shields.io/badge/phase-cadrage-lightgrey)
![Licence : MIT](https://img.shields.io/badge/licence-MIT-blue)
![Contributions bienvenues](https://img.shields.io/badge/contributions-bienvenues-brightgreen)

[Présentation](#présentation) ·
[Le rendu](#le-rendu) ·
[Les matières](#les-matières) ·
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

L'objectif est d'afficher des environnements vastes et beaux sans que la personne qui les crée ait à se soucier de la technique. Le rendu repose sur quatre piliers.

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

Les matières se peignent dans l'éditeur ou s'appliquent par règle. Les modèles existants ne sont pas perdus : des importeurs convertiront maillages texturés, images, nuages de points et cartes de hauteur.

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
| Découper un grand monde | Le chargement se fait en continu, en tâche de fond |
| Choisir une résolution de texture | Le détail est généré à la demande |
| Trier les objets transparents | La transparence ne dépend pas de l'ordre d'affichage |
| Précalculer la lumière | L'éclairage est entièrement dynamique |
| Subir les effets fournis | Les matières sont programmables |

## Principes de conception

- **Tout est point.** Une fonctionnalité qui demande une autre primitive de rendu sort du périmètre.
- **Aucune contrainte technique pour le créateur.** Ce qui peut être automatisé l'est : niveaux de détail, budget, chargement, comblement des trous.
- **La performance se mesure.** L'objectif est d'afficher de très grandes quantités de points avec des performances comparables à celles de Godot. Chaque annonce de performance sera accompagnée d'un banc de test reproductible.
- **La sécurité prime.** Un fichier de modèle est une entrée non fiable : il est validé avant d'être utilisé. Entre une solution rapide et une solution sûre, on choisit la sûre.
- **Un seul format.** L'éditeur et le moteur lisent et écrivent le même fichier.

### Ce que DotEngine n'est pas

- Un moteur généraliste : il ne cherche pas à remplacer Godot, Unity ou Unreal.
- Un moteur hybride : il n'y aura pas de rendu de triangles « en complément ».

## Fonctionnalités

Rien n'est encore livré. Le tableau donne le périmètre visé pour la sortie d'Early Access.

| Domaine | Fonctionnalité | État |
| --- | --- | --- |
| Image | Points posés sur la surface ou face à la caméra | Prévu |
| Image | Comblement des trous, stabilité d'une image à l'autre | Prévu |
| Échelle | Hiérarchie de points, niveau de détail continu, culling | Prévu |
| Échelle | Compression, chargement en continu, instanciation | Prévu |
| Lumière | Éclairage par pixel, ombres, occlusion ambiante | Prévu |
| Lumière | Transparence sans tri, post-traitement | Prévu |
| Lumière | Illumination globale par points | Exploratoire |
| Matières | Règles de répartition, de variation, de relief et de couches | Prévu |
| Matières | Détail généré à la demande | Exploratoire |
| Monde | Terrain, végétation, vent, eau, particules | Prévu |
| Monde | Mode grille pour les jeux voxel | Prévu |
| Format | Format de modèle unique, versionné, validé à la lecture | En cadrage |
| Éditeur | Placer, peindre, effacer et grouper des points | Prévu |
| Éditeur | Peindre des matières | Prévu |
| Import | Maillages texturés, images, nuages de points, cartes de hauteur, voxels | Prévu |
| Runtime | Scène, caméra, entrées, boucle de jeu | Prévu |
| Runtime | Animation, collisions, audio | Prévu |

« Exploratoire » désigne une brique dont la faisabilité reste à démontrer par un prototype.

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
2. lisez l'[architecture du rendu](docs/RENDU.md) et la [feuille de route](ROADMAP.md) ;
3. proposez vos idées ou vos besoins dans les issues : c'est pendant le cadrage qu'elles pèsent le plus.

## Feuille de route

Après le cadrage, le développement avance sur trois axes en parallèle : le rendu, la création et le runtime.

| Étape | Contenu | État |
| --- | --- | --- |
| Cadrage | Choix techniques, spécification du format, prototype de rendu | En cours |
| Axe rendu | Socle, qualité d'image, lumière, matières, débit, environnements | À venir |
| Axe création | Format v1, outil en ligne de commande, éditeur, importeurs | À venir |
| Axe runtime | Scène, entrées, animation, collisions, audio | À venir |
| Version 1.0 | API et format de fichier stables, sortie d'Early Access | À venir |

Le détail se trouve dans [ROADMAP.md](ROADMAP.md).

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

C'est prévu. Des importeurs convertiront les maillages texturés, les images, les nuages de points, les cartes de hauteur et les modèles voxel en points.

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

Les contributions sont les bienvenues, y compris sans écrire de code : idées, retours, relectures de l'architecture et de la feuille de route.

- Lisez [CONTRIBUTING.md](CONTRIBUTING.md) avant de proposer un changement.
- Ouvrez une issue avant tout travail important, pour valider la direction.

## Sécurité

Ne signalez jamais une faille dans une issue publique. La marche à suivre est décrite dans [SECURITY.md](SECURITY.md).

## Licence

DotEngine est distribué sous licence [MIT](LICENSE).
