# Feuille de route

DotEngine est en Early Access. Cette feuille de route donne un ordre, pas des dates.

Après le cadrage, le développement avance sur trois axes en parallèle : le **rendu**, la **création** et le **runtime**. L'architecture visée est décrite dans [docs/RENDU.md](docs/RENDU.md).

## Cadrage (en cours)

- [ ] Choisir le langage et l'API graphique
- [ ] Fixer les plateformes visées
- [ ] Spécifier le format de fichier des modèles
- [ ] Prototype de rendu pour mesurer les performances réelles

## Axe rendu

### R1 - Socle

- [ ] Rendu de points en 2D et en 3D, avec taille, couleur et police
- [ ] Hiérarchie additive construite à l'import
- [ ] Niveau de détail continu par ordre en bruit bleu
- [ ] Culling : hors champ, masqué, de dos
- [ ] Banc de test de performance reproductible

### R2 - Qualité d'image

- [ ] Points posés sur la surface et points face caméra
- [ ] Taille des points calculée d'après la densité locale
- [ ] Comblement des trous à l'écran
- [ ] Accumulation temporelle contre le scintillement
- [ ] Simplification des polices avec la distance

### R3 - Lumière

- [ ] Attributs de matière par point
- [ ] Éclairage par pixel
- [ ] Ombres et ombres de contact
- [ ] Occlusion ambiante et Eye-Dome Lighting
- [ ] Transparence sans tri
- [ ] Post-traitement : plage dynamique étendue, bloom, brouillard, profondeur de champ

### R4 - Matières

- [ ] Règles de répartition, de variation, de relief et de couches
- [ ] Application par règle : pente, altitude, courbure, masque
- [ ] Matières programmables dans un langage restreint et borné
- [ ] Amplification à la demande (exploratoire)

### R5 - Débit

- [ ] Rastérisation des petits points par compute shader
- [ ] Compression des points en mémoire
- [ ] Chargement continu en tâche de fond
- [ ] Budget de points par image ajusté automatiquement
- [ ] Instanciation avec variations

### R6 - Environnements

- [ ] Terrain généré à la demande
- [ ] Dispersion de végétation par règles
- [ ] Vent, eau, ciel, nuages
- [ ] Particules unifiées avec le reste de la scène
- [ ] Mode grille et police cube pour les jeux voxel
- [ ] Illumination globale par points (exploratoire)

## Axe création

### C1 - Format de fichier

- [ ] Format v1 versionné, avec validation stricte à la lecture
- [ ] Outil en ligne de commande : inspection, validation, conversion

### C2 - Éditeur de modèles

- [ ] Placer, peindre et effacer des points
- [ ] Groupes, annuler et rétablir
- [ ] Aimantation sur grille
- [ ] Peinture de matières
- [ ] Lecture et écriture du format du moteur, sans export

### C3 - Importeurs

- [ ] Maillages texturés
- [ ] Images
- [ ] Nuages de points
- [ ] Cartes de hauteur
- [ ] Modèles voxel

## Axe runtime

- [ ] Scène, caméra, entrées, boucle de jeu
- [ ] Animation par groupes
- [ ] Collisions
- [ ] Audio

## Sortie d'Early Access

- [ ] Version 1.0 : API et format de fichier stables
