import { InMemoryIdempotencyStore, type WebhookReceipt } from "./store.ts";

export interface WebhookEvent {
  eventId: string;
  eventType: "payment.captured" | "payment.refunded";
  accountId: string;
  amountCents: number;
}

export function payloadFingerprint(event: WebhookEvent): string {
  return `${event.eventType}|${event.accountId}|${event.amountCents}`;
}

export class LedgerClient {
  private readonly balances = new Map<string, number>();

  balance(accountId: string): number {
    return this.balances.get(accountId) ?? 0;
  }

  async apply(accountId: string, deltaCents: number): Promise<number> {
    const next = this.balance(accountId) + deltaCents;
    this.balances.set(accountId, next);
    return next;
  }
}

export class WebhookProcessor {
  readonly store: InMemoryIdempotencyStore;
  readonly ledger: LedgerClient;

  constructor(store: InMemoryIdempotencyStore, ledger: LedgerClient) {
    this.store = store;
    this.ledger = ledger;
  }

  /**
   * BUGS:
   * 1. Does not check existing records or payload conflicts.
   * 2. Not safe under concurrent duplicate deliveries.
   * 3. Leaves stale "processing" state if `ledger.apply` rejects partway through.
   */
  async handle(event: WebhookEvent): Promise<WebhookReceipt> {
    const fingerprint = payloadFingerprint(event);
    this.store.put({
      eventId: event.eventId,
      payloadFingerprint: fingerprint,
      status: "processing",
    });

    const delta = event.eventType === "payment.captured" ? event.amountCents : -event.amountCents;
    const newBalance = await this.ledger.apply(event.accountId, delta);

    const receipt: WebhookReceipt = {
      eventId: event.eventId,
      accountId: event.accountId,
      amountCents: event.amountCents,
      eventType: event.eventType,
      ledgerBalanceCents: newBalance,
      duplicate: false,
    };
    this.store.put({
      eventId: event.eventId,
      payloadFingerprint: fingerprint,
      status: "applied",
      receipt,
    });
    return receipt;
  }
}
