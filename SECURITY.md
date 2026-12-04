# Security policy

## Reporting a vulnerability

Please do not open a public issue. Use "Report a vulnerability"
(GitHub Security Advisories) at https://github.com/OhLasFar/pixtray/security
for a private report. You get an answer within 7 days, and a fix or a plan
within 30 days for a confirmed issue.

Include: PixTray version, Windows version, steps to reproduce, observed
impact. Do not attach screenshots that contain real data.

## Scope

In particular: bypassing the window denylist or the redaction, reaching
the IPC from another user, writing outside the PixTray folder, any action
capability (click, keystroke) an agent could reach, any outbound network
traffic the user did not agree to.

The threat model is in [docs/security/threat-model.md](docs/security/threat-model.md).

## Supported versions

Only the latest published release gets security fixes.

---

## Français

Ne publiez pas d'issue : utilisez « Report a vulnerability » sur
https://github.com/OhLasFar/pixtray/security (signalement privé, réponse
sous 7 jours). Indiquez la version de PixTray et de Windows, les étapes et
l'impact, sans captures contenant des données réelles. Seule la dernière
version publiée reçoit des correctifs.
