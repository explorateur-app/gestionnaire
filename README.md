# Gestionnaire

Un gestionnaire de tâches gratuit pour Windows 10 et 11, écrit en Rust. Il dit ce qui ralentit le PC, en français.

**[Le site](https://explorateur-app.github.io/gestionnaire/)** · **[Microsoft Store](https://apps.microsoft.com/detail/9MXKS82KXTX5)** (sans « Remplacer ») · **[Télécharger Gestionnaire-Setup.exe](https://github.com/explorateur-app/gestionnaire/releases/latest/download/Gestionnaire-Setup.exe)**

![La page Programmes](https://explorateur-app.github.io/gestionnaire/images/programmes.webp)

## Ce qu'il fait

- **Programmes** : une ligne par programme, avec le processeur, la mémoire, les fichiers et la carte graphique. En haut, une phrase nomme ce qui ralentit le PC.
- **Fin de tâche**, pause, priorité, ouverture du dossier. Les processus dont Windows a besoin pour rester allumé sont protégés.
- **Performances** : les dix dernières minutes. La souris sur un pic montre qui l'a causé.
- **Boîte noire** : écrans bleus, coupures, plantages et ralentissements des 30 derniers jours, avec le coupable probable.
- **Quand c'est fini…** : prévient, met en veille ou éteint le PC quand un programme se ferme ou ne travaille plus. Une minute pour annuler.
- **Démarrage** et **Services** : ce qui se lance tout seul, et ce qui tourne sans fenêtre.
- **À la place de celui de Windows**, en option : <kbd>Ctrl</kbd> <kbd>Maj</kbd> <kbd>Échap</kbd> ouvre alors Gestionnaire. Rien n'est supprimé, un bouton rend la place.

## Ce qu'il ne fait pas

- Montrer le réseau de chaque programme : Windows réserve ce détail à l'administrateur.
- « Booster la RAM » : la vider de force ralentit le PC.
- Se connecter à internet.

## Installer

Lance `Gestionnaire-Setup.exe`. Le programme n'est pas signé : Windows affiche « Windows a protégé votre ordinateur » ; choisis **Informations complémentaires**, puis **Exécuter quand même**. L'empreinte SHA-256 est donnée avec chaque version.

Tout s'installe dans `%LOCALAPPDATA%\Programs\Gestionnaire`, sans droits d'administrateur. Pour l'enlever : Paramètres de Windows, Applications installées.

### Prendre la place de celui de Windows

Cette option demande l'accord de l'administrateur. Elle copie le programme dans `C:\Program Files\Gestionnaire`, puis écrit une valeur `Debugger` sous `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe`, le réglage prévu par Windows pour ouvrir un programme à la place d'un autre. **Rendre la place**, ou la désinstallation, efface la valeur et la copie. Le code est dans [`src/replace.rs`](src/replace.rs).

## Compiler

```
cargo build --release
```

Il faut Rust stable et les outils C++ de Visual Studio. Renommé avec « setup » dans son nom, le programme obtenu devient l'installeur.

- `cargo test --lib` : les tests. Ils n'arrêtent que des programmes qu'ils ont eux-mêmes lancés.
- `examples/essai.rs` : pilote l'interface en mémoire, sans fenêtre, et enregistre des captures.

## Licence

[MIT](LICENSE). Projet indépendant, sans lien avec Microsoft. Polices du site : Bricolage Grotesque et Instrument Sans (SIL Open Font License).
