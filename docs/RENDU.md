# Architecture du rendu

> Document de conception. Rien de ce qui suit n'est encore implémenté : il fixe la cible et l'ordre de construction.

## Sommaire

- [Objectif](#objectif)
- [Vue d'ensemble](#vue-densemble)
- [Les deux régimes d'un point](#les-deux-régimes-dun-point)
- [1. Une image propre](#1-une-image-propre)
- [2. L'échelle](#2-léchelle)
- [3. La lumière](#3-la-lumière)
- [4. Les matières](#4-les-matières)
- [5. Les environnements](#5-les-environnements)
- [6. Le mode grille](#6-le-mode-grille)
- [Ce que le moteur prend en charge](#ce-que-le-moteur-prend-en-charge)
- [Ordre de construction](#ordre-de-construction)
- [Points durs](#points-durs)
- [Références](#références)

## Objectif

Afficher des environnements vastes et beaux uniquement avec des points, sans imposer de contrainte technique à la personne qui les crée.

Trois exigences en découlent :

- la quantité de points d'une scène n'est pas le problème du créateur ;
- le détail de surface n'a pas de résolution ;
- la qualité d'image tient à toutes les distances.

## Vue d'ensemble

```mermaid
flowchart TD
    S["Scène : modèles, instances, matières"] --> H["Hiérarchie de points"]
    H --> C["Sélection : culling et niveau de détail"]
    C --> A["Amplification : détail généré près de la caméra"]
    A --> R["Rastérisation des points"]
    R --> G["Tampons : couleur, normale, matière, profondeur"]
    G --> L["Éclairage par pixel"]
    L --> P["Post-traitement"]
    P --> I["Image"]
```

Quatre piliers portent l'ensemble :

1. une hiérarchie de points avec niveau de détail automatique ;
2. un éclairage calculé par pixel, et non par point ;
3. des matières qui génèrent le détail à la demande ;
4. une image stable, sans trous ni scintillement.

## Les deux régimes d'un point

| Régime | Taille à l'écran | Comportement |
| --- | --- | --- |
| Visible | Plusieurs pixels | La police se lit. C'est la signature visuelle du moteur. |
| Fondu | Un pixel ou moins | Le point se mêle à ses voisins et forme une surface continue. |

Le passage de l'un à l'autre doit être invisible. En dessous de quelques pixels, toutes les polices se ressemblent : une police se simplifie donc avec la distance, en conservant son opacité moyenne. Sans cette précaution, la luminosité d'une surface changerait quand la caméra recule.

Le choix entre points visibles et surface continue appartient au créateur et se règle par matière.

## 1. Une image propre

### Orientation

- **Point posé** : un disque aligné sur la surface. Il la couvre sans trou, même en vue rasante.
- **Point face caméra** : une pastille toujours tournée vers l'observateur. Elle montre la police sans déformation.

### Trous

Trois mécanismes se complètent :

1. la taille de chaque point est calculée d'après la distance à ses voisins ;
2. un passage de reconstruction à l'écran comble les pixels restés vides ;
3. l'amplification génère de nouveaux points près de la caméra (voir [Les matières](#4-les-matières)).

### Scintillement

Quand plusieurs points tombent dans le même pixel, celui qui l'emporte change d'une image à l'autre. C'est le défaut le plus visible des nuages de points.

- Le niveau de détail vise environ un point par pixel.
- Une accumulation temporelle lisse le résultat sur plusieurs images.
- Les bords des points visibles sont adoucis par anticrénelage.

## 2. L'échelle

### Hiérarchie additive

Les points d'un modèle sont rangés dans un arbre spatial. Chaque niveau **ajoute** des points à ceux du niveau précédent, sans doublon. Afficher un modèle de loin revient à s'arrêter tôt dans l'arbre.

La hiérarchie est construite à l'import ou à l'enregistrement. Le créateur ne produit jamais de niveau de détail.

### Ordre en bruit bleu

Dans chaque nœud, les points sont rangés de façon que n'importe quel début de liste soit déjà bien réparti. Le niveau de détail devient continu : on affiche les `n` premiers points, sans saut visible.

### Culling

Sont écartés avant affichage : les nœuds hors champ, les nœuds masqués par d'autres, les points de dos, et les points plus petits qu'un pixel au-delà du budget.

### Rastérisation hybride

- Les petits points sont tracés par un compute shader. Les mesures publiées par Schütz et al. font état d'un gain pouvant atteindre un ordre de grandeur par rapport au rendu de points natif du GPU.
- Les grands points, ceux dont la police se lit, passent par la rastérisation classique.

### Compression et chargement

- Les positions sont quantifiées par rapport au nœud qui les contient.
- La cible est de 8 à 12 octets par point en mémoire.
- Les nœuds sont chargés en tâche de fond, par ordre de priorité à l'écran.

### Instanciation

Un modèle est stocké une fois et affiché autant de fois que nécessaire, avec des variations par instance : teinte, échelle, graine aléatoire. Chaque instance choisit son propre niveau de détail.

### Grands mondes

Les positions sont exprimées par rapport à la caméra et la profondeur est inversée, pour garder la précision sur de très grandes distances.

## 3. La lumière

### Attributs de matière

Chaque point peut porter une normale, une rugosité, un caractère métallique et une émission.

### Éclairage par pixel

Les points remplissent des tampons intermédiaires (couleur, normale, matière, profondeur). L'éclairage est ensuite calculé une fois par pixel. Son coût dépend de la résolution de l'image, plus du nombre de points.

### Ombres

Les ombres sont produites par des cartes de profondeur rendues avec le même moteur de points, complétées par des ombres de contact à l'écran.

### Relief et occlusion

- L'occlusion ambiante renforce les creux et les contacts.
- L'Eye-Dome Lighting donne du relief à partir de la seule profondeur. Il sert aux points sans normale, comme les nuages bruts importés.

### Illumination globale

Les niveaux grossiers de la hiérarchie servent de cache de lumière : rebonds, éclairage du ciel, points émissifs qui éclairent leurs voisins. Brique exploratoire.

### Transparence

La transparence ne repose pas sur un tri des points, trop coûteux à cette échelle. Elle combine un tramage par pixel et l'accumulation temporelle.

### Post-traitement

Plage dynamique étendue, bloom, brouillard, étalonnage des couleurs. La profondeur de champ agrandit chaque point flou : le flou prend naturellement la forme de la police.

## 4. Les matières

### Une matière est une règle

Une matière ne stocke pas d'image. Elle décrit comment une surface se couvre de points :

| Aspect | Ce que la règle fixe |
| --- | --- |
| Répartition | Densité, motif (bruit bleu, grille, hexagones, lignes de flux) |
| Variation | Palette pilotée par du bruit, tailles, mélange de polices |
| Relief | Déplacement réel des points le long de la normale |
| Couches | Superpositions conditionnées par la pente, l'altitude ou la courbure |
| Lumière | Rugosité, métal, émission |

### Amplification à la demande

Près de la caméra, le moteur génère les points de détail sur le GPU, à partir de la règle et d'une graine. Le résultat est déterministe : la même graine produit toujours les mêmes points. Au loin, seuls les points de base subsistent.

Conséquences :

- le détail n'a pas de résolution ;
- la mémoire ne grossit pas avec le niveau de zoom ;
- les trous de près disparaissent.

### Appliquer une matière

- **Au pinceau**, dans l'éditeur.
- **Par règle** : selon la pente, l'altitude, la courbure ou un masque.
- **Par import** : un maillage texturé est échantillonné en points, ses textures deviennent des attributs de points.

### Matières programmables et sécurité

Les créateurs peuvent écrire leurs propres règles. Une règle livrée avec un modèle est une entrée non fiable, au même titre que le fichier qui la contient :

- le langage des règles est restreint et ne donne accès ni aux fichiers ni au réseau ;
- le temps de calcul et le nombre de points générés sont bornés ;
- une règle invalide est rejetée au chargement, jamais exécutée partiellement.

## 5. Les environnements

- **Terrain** : généré à la demande à partir d'une carte de hauteur ou d'une fonction, avec des matières par biome.
- **Dispersion** : herbe, arbres et rochers sont placés par règles de densité, puis instanciés.
- **Vent** : les points se déplacent dans le shader. Feuillages et herbes s'animent pour un coût négligeable.
- **Eau, ciel, nuages** : des points comme les autres, avec leurs matières.
- **Particules** : la même primitive que le reste de la scène, avec une durée de vie. Il n'y a pas de système d'effets séparé.
- **Transformations** : dissoudre, assembler ou faire éclater un modèle revient à déplacer ses points.

## 6. Le mode grille

Un voxel est un point contraint : aligné sur une grille, de taille fixe, avec une police en forme de cube.

- Les positions se déduisent de la grille : il reste presque uniquement la couleur à stocker.
- L'occupation d'une case répond directement aux questions de collision.
- La police cube est dessinée en volume, avec ses trois faces visibles, et non comme un carré face caméra.

Points libres et points sur grille partagent le même rendu, le même format et le même éditeur. Ils peuvent cohabiter dans une scène.

## Ce que le moteur prend en charge

| Contrainte habituelle | Réponse du moteur |
| --- | --- |
| Fabriquer des niveaux de détail | Hiérarchie construite à l'import |
| Respecter un budget de points | Budget par image ajusté au matériel et à la fluidité visée |
| Découper un grand monde | Chargement continu, positions relatives à la caméra |
| Choisir une résolution de texture | Détail généré à la demande |
| Trier les objets transparents | Transparence sans tri |
| Précalculer la lumière | Éclairage entièrement dynamique |
| Subir les effets fournis | Matières programmables |

## Ordre de construction

1. **Socle** : hiérarchie, niveau de détail continu, culling, banc de test.
2. **Qualité d'image** : orientation des points, comblement des trous, stabilité temporelle.
3. **Lumière** : tampons intermédiaires, éclairage par pixel, ombres, post-traitement.
4. **Matières** : règles, puis amplification à la demande.
5. **Débit** : rastérisation par compute shader, compression, chargement continu.
6. **Environnements** : importeurs, terrain, dispersion, illumination globale.

La rastérisation par compute shader arrive tard à dessein : elle accélère un rendu déjà correct, elle ne le rend pas plus beau.

## Points durs

- **La stabilité temporelle et la qualité de très près.** C'est là que les moteurs de points échouent le plus souvent.
- **L'amplification à la demande.** C'est la brique à plus forte valeur, et la moins balisée.
- **L'illumination globale.** Elle relève encore de la recherche à cette échelle.
- **Le Gaussian splatting n'est pas retenu comme base.** Il impose un tri, s'éclaire mal en dynamique et s'édite difficilement. Il reste envisageable comme format d'import.

## Références

Travaux dont cette architecture s'inspire :

- Grossman et Dally, *Point Sample Rendering*, 1998.
- Pfister et al., *Surfels: Surface Elements as Rendering Primitives*, 2000.
- Rusinkiewicz et Levoy, *QSplat: A Multiresolution Point Rendering System for Large Meshes*, 2000.
- Zwicker et al., *Surface Splatting*, 2001.
- Gobbetti et Marton, *Layered Point Clouds*, 2004.
- Botsch et al., *High-Quality Surface Splatting on Today's GPUs*, 2005.
- Marroquim et al., *Efficient Point-Based Rendering Using Image Reconstruction*, 2007.
- Christensen, *Point-Based Approximate Color Bleeding*, 2008.
- Boucheny, *Eye-Dome Lighting*, 2009.
- Enderton et al., *Stochastic Transparency*, 2010.
- Evans, *Learning from Failure*, présentation du moteur de Dreams, 2015.
- Schütz, *Potree: Rendering Large Point Clouds in Web Browsers*, 2016.
- Wyman et McGuire, *Hashed Alpha Testing*, 2017.
- Schütz et al., *Rendering Point Clouds with Compute Shaders and Vertex Order Optimization*, 2021.
- Halen et al., *Global Illumination Based on Surfels*, 2021.
- Schütz et al., *Software Rasterization of 2 Billion Points in Real Time*, 2022.
- Kerbl et al., *3D Gaussian Splatting for Real-Time Radiance Field Rendering*, 2023.
