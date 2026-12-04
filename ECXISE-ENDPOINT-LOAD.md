# ECXISE ENDPOINT LOAD — SE (ROOK/Alex) — 2026-10-20
# For: CIO (OBI-WAN) -> SE (ROOK) delegation on PROJECT AXENODE (Rev C)

## 1. ENDPOINT DEFINITION (from estate registers — live tool output)

| Field | Value |
|---|---|
| **Endpoint** | ECXISE |
| **Role** | Sales Engineer |
| **Dept** | D-RVN (Revenue) |
| **Wrapper** | ecxise:analyst |
| **Register status** | live (contractors.json R-13) |
| **Source** | enokqa-bcr/ecxise/ (SKILL.md, contract.md, server_route.py) — **not present on this host** |
| **Capability lens** | ROI/TCO analysis; sales motions RS-01..RS-08 (ecxi-ai.json) |

## 2. LOAD STATUS

- **Definition:** LOADED — persona, dept, wrapper, and motion set read from
  `/root/hermes-workspace/hermes/registers/contractors.json` (R-13) and
  `ecxi-ai.json` (Sales Engineer capability lines).
- **Runtime:** NOT INSTANTIATED — the wrapper runtime source (enokqa-bcr/ecxise/)
  does not exist on this host; no server was fabricated. The endpoint is used
  here as the CONFIGURATION GOVERNING SE (ROOK) conduct on AXENODE commercial
  work (ROI/TCO framing, motion selection), not as a running service.

## 3. CIO -> SE DELEGATION CHAIN (AXENODE Rev C)

| Hop | Gate | From | To | Scope |
|---|---|---|---|---|
| 1 | G-03 | CIO (OBI-WAN) | SE (ROOK/Alex) | Systems engineering tasks on AXENODE |
| 2 | G-07 | CIO | SE (ROOK) | PHILOS-mode long-horizon analysis |
| 3 | HITL | SE | CTO/CIO | All consequential actions escalate back |

## 4. SE CONDUCT UNDER ECXISE (AXENODE mapping)

| Motion | AXENODE Use |
|---|---|
| ROI/TCO analysis | 48 MW / 100x ECXI 1K cost-per-MW framing vs the $12.95M BOM total |
| RS motions (RS-01..RS-08) | Quote/invoice reconciliation support (PRES+CTO gate) |
| Evidence discipline | Every figure cited from a Rev C file; no invented numbers |

---
*Generated 2026-10-20 under the Estate and ECXI-AI Executive Framework v1.0.0-CHESS.*
