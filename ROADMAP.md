# Feuille de route

DotEngine est en Early Access. Cette feuille de route donne un ordre, pas des dates.

Le cadrage est terminé. Le développement avance sur trois axes en parallèle : le **rendu**, la **création** et le **runtime**. L'architecture est décrite dans [docs/RENDU.md](docs/RENDU.md).

## Cadrage

- [x] Choisir le langage et l'API graphique : Rust et wgpu
- [x] Fixer les plateformes visées : Linux, Windows et macOS
- [x] Spécifier le format de fichier des modèles
- [x] Prototype de rendu pour mesurer les performances réelles

## Axe rendu

### R1 - Socle

- [x] Rendu de points en 2D et en 3D, avec taille, couleur et police
- [x] Hiérarchie additive construite à l'import
- [x] Niveau de détail continu par ordre en bruit bleu
- [x] Culling : hors champ, masqué, de dos
- [x] Banc de test de performance reproductible

### R2 - Qualité d'image

- [x] Points posés sur la surface et points face caméra
- [x] Taille des points calculée d'après la densité locale
- [x] Comblement des trous à l'écran
- [x] Accumulation temporelle contre le scintillement
- [x] Simplification des polices avec la distance

### R3 - Lumière

- [x] Attributs de matière par point
- [x] Éclairage par pixel
- [x] Ombres et ombres de contact
- [x] Occlusion ambiante et Eye-Dome Lighting
- [x] Transparence sans tri
- [x] Lampes, ciel et nuit
- [x] Post-traitement : plage dynamique étendue, bloom, brouillard, étalonnage
- [ ] Profondeur de champ

### R4 - Matières

- [x] Règles de répartition, de variation, de relief et de couches
- [x] Application par règle : pente, altitude, courbure, masque
- [x] Matières programmables dans un langage restreint et borné
- [x] Amplification à la demande

### R5 - Débit

- [x] Rastérisation des petits points par compute shader
- [x] Compression des points en mémoire
- [x] Paysages et blocs fabriqués en tâche de fond autour de la caméra
- [ ] Chargement morceau par morceau d'un seul modèle géant
- [x] Budget de points par image ajusté automatiquement
- [x] Instanciation avec variations

### R6 - Environnements

- [x] Terrain généré à la demande
- [x] Dispersion de végétation par règles
- [x] Vent, eau, ciel, nuages
- [x] Particules unifiées avec le reste de la scène
- [x] Mode grille et police cube pour les jeux voxel
- [ ] Écume près des rivages
- [ ] Illumination globale par points (exploratoire)

## Axe création

### C1 - Format de fichier

- [x] Format v1 versionné, avec validation stricte à la lecture
- [x] Outil en ligne de commande : inspection, validation, conversion

### C2 - Éditeur de modèles

- [x] Placer, peindre et effacer des points
- [x] Groupes, annuler et rétablir
- [x] Aimantation sur grille
- [x] Peinture de matières
- [x] Lecture et écriture du format du moteur, sans export
- [x] Animations par images clés
- [ ] Aperçu du vent

### C3 - Importeurs

- [x] Maillages texturés
- [x] Images
- [x] Nuages de points
- [x] Cartes de hauteur
- [x] Modèles voxel

## Axe runtime

- [x] Scène, caméra, entrées, boucle de jeu
- [x] Animation par groupes
- [x] Collisions
- [x] Corps solides, personnages, capteurs
- [x] Particules et interface en points
- [x] Son dans l'espace, écho, bruitages fabriqués
- [x] Jeu sans fenêtre, pour les tests
- [ ] Liaisons entre corps : charnières, ressorts
- [ ] Sons compressés
- [ ] Une manette par joueur

## Sortie d'Early Access

- [ ] Essais sur des machines Windows et macOS
- [ ] Performances comparées à celles de Godot, à scène égale
- [ ] Première version publiée
- [ ] Version 1.0 : API et format de fichier stables
