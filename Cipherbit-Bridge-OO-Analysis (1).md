# Cipherbit DAF-to-Polygon Treasury Bridge — Object-Oriented Analysis

**Module**: `src/ai/cipherbit/bridge.py` | **Tests**: `tests/test_bridge.py` (38 bridge tests, 71 total passing) | **Date**: 2026-10-09

## Scope

A reporting and reconciliation bridge between a Fidelity Charitable Donor-Advised Fund (TradFi) and a Polygon-based smart contract (K10_BCR_Treasury). This module **never moves funds, holds private keys, broadcasts transactions, or approves anything on its own**. It records and reconciles evidence the operator provides; it does not make an all-clear determination from missing or unrelated evidence.

## Verified external facts

- Fidelity Charitable grants support most IRS-qualified **501(c)(3) public charities**; each recommendation is subject to Fidelity's review and due diligence, and grants are typically disbursed within ~10 business days after approval. ([Fidelity Charitable](https://www.fidelitycharitable.org/giving-account/supported-charities.html), [Recommending a Grant](https://www.fidelitycharitable.org/giving-account-guide/recommending-a-grant.html))
- USDC on Polygon PoS mainnet is `0x3c499c542cEF5E3811e1192ce70d8cC03d5c3359`. ([Circle Docs](https://developers.circle.com/stablecoins/usdc-contract-addresses))
- The K10_BCR_Treasury contract's deployed address, chain, and source **have not been supplied or verified in this session**. `recordCharterGift()` and `creditCapex()` signatures are taken from the operator's description and have **not been verified against actual Solidity source**. Do not treat a recorded contract event as proof of token funding without confirming the contract's token-handling semantics.

## Domain model (frozen dataclasses; ports-and-adapters)

| Object | Responsibility |
|---|---|
| `GrantFundingCase` | Aggregate root; reference code, USD amount (finite `Decimal`), purpose (`R&D`/`CapEx`), idempotency |
| `GrantAuthorization` | Donor's grant recommendation; not Fidelity's approval or disbursement |
| `BankReceipt` | Bank-side settlement observation; labeled `EvidenceProvenance` |
| `ConversionExecution` | Custodian-side conversion; must be `completed` and reconciles to `input + observed_fee == grant amount` |
| `ApprovalRecord` | Approval bound to exact action/amount/treasury/chain/token/operation; `simulated=True` by default; `PAWN` rejected |
| `TreasuryFundingIntent` | Proposed on-chain deposit; validated against `ApprovalRecord` and `BridgeConfig` |
| `ChainObservation` | Read-only on-chain receipt; requires `receipt_success=True`, valid tx/block hash, `EvidenceProvenance` finality, sender/recipient |
| `ReconciliationResult` | Output of `reconcile()`; `matched` / `mismatch` / `blocked` / `incomplete` |
| `EvidenceProvenance` | Enum: `simulated` / `unverified` / `provider-verified`; attached to every evidence record |

### Provider failure is never silent

`reconcile()` wraps adapter calls in a `try/except`; a provider failure returns an
`incomplete` result rather than a stale `matched`. A fresh adapter on a hydrated
case will re-observe live evidence; hydration alone is not an evidence source.

## Ports and adapters

| Port | Mock adapter | Real adapter (to be swapped in) |
|---|---|---|
| `BankAdapter.observe_receipt()` | `MockBankAdapter` | Plaid (read-only) |
| `CustodianAdapter.observe_conversion()` | `MockCustodianAdapter` | Coinbase Prime (read-only) |
| `TreasuryAdapter.observe_funding()` | `MockTreasuryAdapter` | web3.py (read-only) |

## Services

- `BridgeService`: case creation, evidence attachment (validated against `BridgeConfig`), multi-stage reconciliation, and BCR evidence-chain export.
- `BridgeRepository`: SQLite-backed durable persistence with unique external references and reconciliation history.
- `runbook(config)`: operator-facing pre-flight checklist (see below).

## Reconciliation state machine

```
CASE_CREATED
   ├── (no auth attached)                    -> incomplete
   ├── (bank amount ≠ grant amount)          -> mismatch
   ├── (memo reference ≠ auth grant_ref)    -> mismatch
   └── BANK_SETTLEMENT_OBSERVED
        ├── (custodian not observed)         -> incomplete
        ├── (conversion status ≠ completed)  -> incomplete
        ├── (input + fee ≠ grant amount)     -> mismatch
        └── CONVERSION_ORDER_OBSERVED
             ├── (no funding intent)          -> incomplete
             ├── (no ApprovalRecord)          -> incomplete
             ├── (no on-chain obs)            -> incomplete
             └── TREASURY_FUNDING_OBSERVED
                  ├── (chain ID mismatch)    -> mismatch
                  ├── (contract mismatch)     -> mismatch
                  ├── (token address mismatch) -> mismatch
                  ├── (recipient ≠ treasury) -> mismatch
                  ├── (transferred units ≠ conversion output) -> mismatch
                  ├── (approval amount ≠ observed) -> mismatch
                  ├── (confirmations < reorg_safe_confirmations) -> incomplete
                  └── RECONCILED (matched)
```

## Safety boundaries (fail-closed)

1. **`execution_enabled` gates side-effecting actions only.** A reporting bridge can reconcile an externally approved transaction with `execution_enabled=False`; this is the default and is not required to complete reconciliation.
2. **Missing authorization is not treated as a reference match.** `references_matched` requires an attached `GrantAuthorization`.
3. **Cross-case evidence is rejected.** Every `attach_*` and `confirm()` validates `case_id`; `reconcile()` re-validates case binding on adapter responses.
4. **External references are unique** across cases (bank and custodian).
5. **Conversion status must be `completed`**, and `input_amount_usd + observed_fee_usd` must equal the grant amount (documented cash residual required otherwise). Conversion asset must equal the configured token symbol.
6. **On-chain receipt must be a success** (reverted receipts are rejected at construction), must match the configured token address and treasury recipient, must equal the conversion output, and must match the approval amount.
7. **Reorg safety requires `EvidenceProvenance.PROVIDER_VERIFIED` finality AND the configured number of confirmations.** A supplied count alone does not establish canonicality; a mock cannot claim reorg-safety. A receipt that disappears (reorg or reversal) causes a subsequent reconcile to return `incomplete`, not stay `matched`.
8. **`PAWN` cannot provide approvals.** Approval authority is not verified by this module; the operator's separate governance pipeline (see `governance.py`) must verify it. Approval binds to exact token_address/token_symbol/operation/amount.
9. **Provider failures are never silent.** `reconcile()` catches adapter exceptions and returns `incomplete` with an explicit note.
10. **Repository rules are explicit, not silent.** INSERT fails if an external reference is bound to a different case; a case overwrite with a changed reference_code or amount is rejected. A hydrated service restores the case_id idempotency (duplicate create_case is rejected) but hydration alone is not an evidence source — adapters must re-observe live evidence.
11. **Simulated evidence is labeled `EvidenceProvenance.SIMULATED`.** Mock providers cannot claim `provider-verified`.

### Restart / replay

`BridgeRepository.load_case_state(case_id)` returns a `BridgeCaseState` rehydrated from SQLite. `BridgeRepository.load_into_service(service, case_id)` hydrates a live `BridgeService` and restores reference-code idempotency (duplicate `create_case` raises). On restart, read-only adapters will re-query live data; the same result must reproduce.

## BCR evidence chain

`BridgeService.evidence_chain(case_id)` builds per-hop SHA-256 digests for:

1. Grant authorization (labeled `unverified`)
2. Bank arrival (labeled by `EvidenceProvenance` on the receipt)
3. Conversion (labeled by `EvidenceProvenance` on the conversion)
4. On-chain funding (labeled by `EvidenceProvenance` finality)
5. Approval record (labeled `simulated` or `unverified`)

Each hop includes timestamps. Missing evidence is explicitly marked `"missing": true` — never fabricated. The chain's `bc_note` states plainly that this mapping does **not** establish BCR observer access, provenance, immutable anchoring, or actual funding; the observer-access and actual-funding assessment is left **UNSUPPORTED** until the required evidence exists.

## Operator runbook (pre-flight checklist)

Do not skip:

- [ ] Confirm the 501(c)(3) nonprofit's EIN and tax-exempt status via IRS records and Fidelity's grant-recommendation flow.
- [ ] Confirm the grant purpose aligns with the nonprofit's charitable mission and the `R&D`/`CapEx` categories.
- [ ] Confirm the nonprofit's charitable purpose does not improperly benefit commercial Cipherbit operations (related-party review).
- [ ] Obtain and review the K10_BCR_Treasury contract's deployed address, chain, and Solidity source.
- [ ] Confirm whether `recordCharterGift()` and `creditCapex()` actually transfer tokens, require an allowance, or merely record accounting. Do not treat a recorded event as proof of funding without confirming token-transfer semantics.
- [ ] Confirm the custodian identity and arrangement. The custodian holds keys; the bridge does not.
- [ ] Confirm the bank-monitoring source is configured for the nonprofit's actual bank account.

### Fidelity-specific references

- [Fidelity Charitable — Charities You Can Support](https://www.fidelitycharitable.org/giving-account/supported-charities.html) (eligibility, 501(c)(3) limitations)
- [Fidelity Charitable — Recommending a Grant](https://www.fidelitycharitable.org/giving-account-guide/recommending-a-grant.html) (timeline ~10 business days, special-purpose designations)
- [Circle Docs — USDC contract addresses](https://developers.circle.com/stablecoins/usdc-contract-addresses) (Polygon PoS mainnet)

## CLI and configuration

- `config/bridge.example.json` — validated template; no secrets. `treasury_address` is a labeled placeholder that must be replaced with the verified deployment.
- `cipherbit-ai bridge-dryrun --bridge-config config/bridge.example.json --bridge-db deliverables/bridge-ops.sqlite` — runs a fully-simulated dry-run and persists results. See `deliverables/bridge-dryrun-example.json`.

## Open items blocking live activation

1. Verified K10_BCR_Treasury contract address, chain ID, and Solidity source (or ABI).
2. Nonprofit's EIN and charitable-purpose documentation (and related-party review if any benefit flows to commercial Cipherbit operations).
3. Selected bank-monitoring provider (e.g., Plaid) and custodian (e.g., Coinbase Prime) — read-only credentials, configured separately.
4. Verification that `recordCharterGift()`/`creditCapex()` actually transfer tokens vs. only record accounting.

This document is a scaffold; it does not constitute legal, tax, or compliance advice.
