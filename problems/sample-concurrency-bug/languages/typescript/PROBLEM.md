# Order Book Lock-Ordering Deadlock

## Context

An internal matching engine tracks user balances across multiple accounts. Under concurrent async transfers between pairs of accounts (`A -> B` and `B -> A`), worker tasks occasionally deadlock.

## Task

1. Identify the root cause of the deadlock in `src/ledger.ts`.
2. Fix the concurrency bug while preserving atomicity and avoiding global coarse-grained locking that serializes unrelated account pairs.
3. Verify your fix against the public test suite (`node --test tests/public/ledger.public.test.ts`).

## Constraints

- Transfers between disjoint pairs of accounts (`A -> B` and `C -> D`) must still execute concurrently.
- Do not change the public method signatures of `Ledger`.
