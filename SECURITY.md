# Politique de sécurité

## Signaler une vulnérabilité

N'ouvrez pas d'issue publique. Utilisez « Report a vulnerability »
(GitHub Security Advisories) sur https://github.com/OhLasFar/pixtray/security
pour un signalement privé. Réponse sous 7 jours, correctif ou plan sous
30 jours pour une faille confirmée.

Indiquez : version de PixTray, version de Windows, étapes de
reproduction, impact observé. Ne joignez pas de captures contenant des
données réelles.

## Périmètre

En particulier : contournement de la denylist ou du masquage, accès à
l'IPC depuis un autre utilisateur, écriture hors du dossier PixTray,
toute capacité d'action (clic, frappe) atteignable par un agent, tout
trafic réseau sortant non consenti.

Le modèle de menace est dans [docs/security/threat-model.md](docs/security/threat-model.md).

## Versions supportées

Seule la dernière version publiée reçoit des correctifs de sécurité.
