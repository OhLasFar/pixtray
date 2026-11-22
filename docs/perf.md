# Budget de performance (U5)

Mesures du 22/11/2026, build `--release`, Windows 11, 2 écrans 1920×1080
à 100 %, instance isolée (`PIXTRAY_DATA_DIR` + `PIXTRAY_INSTANCE`).

| Métrique | Cible | Mesuré | Statut |
|---|---|---|---|
| Raccourci → overlay visible | < 150 ms | ~33 ms (spike F3, même code overlay) | OK |
| Capture → fichier PNG, CLI (démarrage du process inclus) | < 300 ms (vers presse-papiers) | 328 ms médiane | Écart : le chemin raccourci tourne dans l'app déjà lancée (pas de démarrage de process) ; à mesurer sur ce chemin |
| RAM au repos (app tray) | < 60 Mo | 32 Mo working set, 7 Mo privés | OK |
| RAM après 5 captures agent | - | 68 Mo working set | Info (moteur OCR + police chargés) |
| CPU au repos | ≈ 0 % | 0,3 % (réveil de la boucle tray toutes les 100 ms) | OK, optimisable (attente sur événements) |
| Capture agent `capture` écran, OCR + masquage | - | 465 ms médiane, image 193 Ko base64 (< 1 Mo) | OK |
| Binaire `pixtray.exe` | installeur < 20 Mo | 21,7 Mo non compressé | Écart à revoir au packaging (P1) : installeur compressé attendu ~8 Mo |

Reproduire : `python scripts/perf.py target/release/pixtray.exe` (voir
`scripts/perf.py`).

Non fait au MVP : bench automatique en CI avec alerte à +20 %. Le script
ci-dessus sert de référence manuelle à chaque jalon.
