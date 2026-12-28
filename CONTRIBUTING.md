# Contribuer à DotEngine

Merci de l'intérêt que vous portez au projet. DotEngine est en Early Access : les bases bougent encore beaucoup.

## Où aider pendant le cadrage

Il n'y a pas encore de code. Les contributions les plus utiles sont :

- relire l'[architecture du rendu](docs/RENDU.md) et signaler ce qui manque ou ne tient pas ;
- commenter la [feuille de route](ROADMAP.md) : ordre des étapes, oublis, priorités ;
- décrire un besoin concret de créateur : un type de jeu, un environnement, une matière.

## Avant de commencer

- Ouvrez une issue avant tout changement important, pour valider la direction.
- Une pull request traite un seul sujet.
- Les failles de sécurité ne passent jamais par une issue publique : voir [SECURITY.md](SECURITY.md).

## Règles du projet

- **Tout est point.** Une fonctionnalité qui introduit une autre primitive de rendu sort du périmètre.
- **Aucune contrainte technique pour le créateur.** Une fonctionnalité qui l'oblige à gérer un budget, un niveau de détail ou un découpage doit être repensée.
- **La sécurité prime.** Entre une solution rapide et une solution sûre, on choisit la sûre. Toute donnée venant d'un fichier ou du réseau est validée avant usage.
- **La performance se mesure.** Une annonce de gain s'accompagne d'une mesure reproductible.

## Règles de code

- **Peu de commentaires.** Un commentaire explique un « pourquoi » non évident. Il ne paraphrase pas le code.
- Un changement visible par les utilisateurs met à jour le [journal des modifications](CHANGELOG.md).

## Commits

- Un message court à l'impératif, puis le détail si nécessaire.
- Un commit ne mélange pas plusieurs sujets.

## Licence

En contribuant, vous acceptez que votre contribution soit distribuée sous licence [MIT](LICENSE).
