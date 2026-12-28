# Politique de sécurité

## Versions prises en charge

DotEngine est en Early Access. Seule la dernière version publiée reçoit des correctifs de sécurité.

## Signaler une faille

N'ouvrez pas d'issue publique pour une faille de sécurité.

Utilisez le signalement privé de GitHub : onglet **Security** du dépôt, puis **Report a vulnerability**.

Merci d'indiquer :

- la version ou le commit concerné ;
- les étapes pour reproduire le problème ;
- l'impact que vous estimez.

## Modèle de menace

Un jeu charge des contenus qu'il ne maîtrise pas : modèles téléchargés, mods, créations d'autres joueurs. DotEngine considère donc comme **non fiables** :

- les fichiers de modèles ;
- les matières programmables livrées avec un modèle ;
- les fichiers passés aux importeurs.

## Périmètre

Sont notamment considérés comme des failles :

- un fichier qui provoque un plantage, une corruption mémoire ou une consommation de ressources non bornée ;
- une matière programmable qui sort de son bac à sable, lit ou écrit un fichier, accède au réseau ou dépasse ses limites de calcul ;
- une exécution de code à partir d'un fichier ou d'une donnée réseau ;
- une écriture ou une lecture de fichier en dehors des chemins attendus.
