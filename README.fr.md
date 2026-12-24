<div align="center">

<img src="assets/brand/jayu-os-256.png" alt="Logo de JAYU OS" width="128">

### JAYU OS — ORION Intelligence

*Your desktop. Your universe. Your intelligence.*

  Un cadre autour de l'écran, une barre verticale et des panneaux qui sortent
  de ses bords, colorés avec Material You d'après votre fond d'écran.

  [English](README.md) · [Español](README.es.md) · [Français](README.fr.md)

</div>

![JAYU OS sous Windows : le bureau au dragon et ses widgets](assets/screenshots/jayu-os-escritorio-dragon.jpg)

**Statut.** Version précoce. Les tests sur un PC Windows réel restent à faire. En développement, pas encore disponible : déplacer icônes et dossiers entre écrans, la galerie de fonds, JAYU Update, ORION AI HUB et sa mémoire, ORION Voice, Google Calendar, JAYU News et SENTINEL.

JAYU OS apporte l'allure et le comportement de
[Caelestia](https://github.com/caelestia-dots/shell), le shell Quickshell pour
Hyprland, à Windows 10 et 11. Il est écrit en Rust sur Direct3D,
Direct2D et DirectComposition ; il partage le design de Caelestia, pas son code.

## Fonctions

- **Une seule surface continue** : un cadre fin autour de chaque écran, la
  barre à gauche, et des panneaux qui fondent hors du cadre avec le mouvement
  expressif de Material 3. Les fenêtres maximisées restent dans le cadre.
- **Barre** : logo (ouvre le lanceur), bureaux virtuels avec indicateur animé
  et leurs applications, fenêtre active, icônes masquées, horloge verticale,
  état réseau/Bluetooth/batterie, bouton d'alimentation. La batterie ouvre
  un panneau avec le niveau, la charge et l'économiseur d'énergie.
- **Tableau de bord** (bord haut) : utilisateur, grande horloge, calendrier,
  ressources et lecture en cours. L'onglet **Météo** affiche les conditions
  animées, la température, le ressenti, l'humidité, le vent, la pluie,
  le lever/coucher du soleil, les prochaines heures et sept jours.
- **Lanceur** (touche Windows seule) : recherche floue des applications du
  menu Démarrer ; `>` pour les commandes (calculatrice, fonds d'écran,
  variantes de couleurs, clair/sombre, session).
- **Applications épinglées** dans la barre, et une **bulle** pour les
  applications en arrière-plan avec un menu contextuel.
- **Menu de session**, **curseurs de volume et luminosité** (DDC/CI).
- **Material You** à partir du fond d'écran, de la couleur d'accent ou d'une
  couleur choisie.
- **Paramètres** façon Nexus en huit langues ; `shell.json` modifiable à la main.

Fonctionnement et feuille de route : [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Son propre bureau

JAYU OS peut remplacer le bureau de Windows par le sien, dessiné sur le GPU
juste devant le fond d'écran (Paramètres → Panneaux → *Bureau*).

- **Vos icônes, synchronisées** avec la disposition de Windows ; sélection
  multiple, glisser-déposer, cases qui s'illuminent sous le pointeur.
- **Menus modernes** qui gardent les commandes de Windows (Ouvrir avec,
  Propriétés…).
- **Catégories** : des boîtes qui trient les icônes par type et se déplacent
  comme des widgets.
- **Widgets** : horloge, musique (cinq styles), paroles, calendrier, notes,
  système et votre usage de Claude Code (lu localement).
- **Paroles Beautiful** façon Apple Music, chaque mot s'illuminant au
  moment où il est chanté, aussi dans l'îlot.
- **Un éditeur** avec inspecteur : style, couleur, fond (verre, verre
  liquide, uni, aucun), inclinaison 3D en direct, police, taille d'origine.
- **Thèmes de bureau** : sept préréglages en un clic.

## Captures d'écran

<table>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-lanzador.jpg" alt="Lanceur : applications épinglées et catégories"><br><sub>Lanceur : applications épinglées et catégories</sub></td>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-reloj-y-musica.jpg" alt="Horloge, calendrier et musique"><br><sub>Horloge, calendrier et musique</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-bosque-magico.jpg" alt="Bureau avec le fond de la forêt magique"><br><sub>Bureau avec le fond de la forêt magique</sub></td>
<td width="50%"></td>
</tr>
</table>

## Installer

**[Télécharger JAYU-OS-Setup.exe](https://github.com/jayu123-lab/JAYU-OS/releases/latest/download/JAYU-OS-Setup.exe)**
(Windows 10 1903 ou ultérieur, ou Windows 11 ; 64 bits).

## Compiler

```powershell
cargo run -p norbanner
cd apps\settings; pnpm install; pnpm tauri dev
```

## Crédits

JAYU OS est une bifurcation de Norbanner, construit à partir de deux projets open source :

- **[Muelle](https://github.com/crafter-station/Muelle)** de Crafter Station
  et contributeurs (MIT) : la base de code Windows dont Norbanner est parti.
- **[Caelestia](https://github.com/caelestia-dots/shell)** de soramane et
  contributeurs : le design que suit Norbanner.

## Licence

[MIT](LICENSE)
