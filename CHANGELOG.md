# Journal des modifications

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/) et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

Tant que DotEngine est en Early Access, les versions portent le suffixe `-ea` et peuvent casser la compatibilité à tout moment.

## [Non publié]

### Ajouté

- **Rendu** : hiérarchie de points et niveau de détail continu, éclairage par pixel, ombres, occlusion, lampes, nuit étoilée, transparence sans tri, lissage temporel, tracé des petits points par calcul, écart des points ajusté au temps de calcul visé.
- **Matières** : langage de règles borné, relief réel, couches, détail fabriqué de près, seize matières fournies.
- **Paysages** : terrain sans bords, herbe, arbres, rochers, eau, vent et nuages, fabriqués autour de la caméra.
- **Mondes en blocs** : sortes de blocs, générateur, creusement et construction, lumière, sauvegarde.
- **Runtime** : boucle de jeu, objets, animations, clavier, souris et manette, particules, interface en points, jeu sans fenêtre pour les tests.
- **Physique** : corps solides, personnages, plateformes mobiles, capteurs, formes tirées des points.
- **Son** : mélange en quatre familles, espace, écho, bruitages fabriqués, fichiers WAV.
- **Format DOTM** : version 1, validée à la lecture, avec des limites pour les fichiers de provenance inconnue.
- **Éditeur** `dot-editor` : volumes, pinceaux, sculpture, groupes, matières, animations, récupération après un arrêt brutal.
- **Outil** `dotengine` : conversion, inspection, vérification, export, image d'un modèle, banc de mesure.
- **Import** : glTF, GLB, OBJ, PLY, XYZ, CSV, VOX, PNG, JPEG et cartes de hauteur, avec des points alignés sur les arêtes.
- **Démos** : cour, vallée, blocs, luciole.
- **Guides** : jeu, paysages, blocs, matières, éditeur, outil, format.
- Vérifications automatiques et préparation des versions pour Linux, Windows et macOS.
