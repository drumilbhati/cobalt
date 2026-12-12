export type RecordStatus = "processing" | "applied";

export interface WebhookReceipt {
  eventId: string;
  accountId: string;
  amountCents: number;
  eventType: string;
  ledgerBalanceCents: number;
  duplicate: boolean;
}

export interface IdempotencyRecord {
  eventId: string;
  payloadFingerprint: string;
  status: RecordStatus;
  receipt?: WebhookReceipt;
}

export class IdempotencyConflictError extends Error {
  constructor(message = "idempotency conflict: payload mismatch") {
    super(message);
    this.name = "IdempotencyConflictError";
  }
}

export class InMemoryIdempotencyStore {
  private readonly records = new Map<string, IdempotencyRecord>();

  get(eventId: string): IdempotencyRecord | undefined {
    return this.records.get(eventId);
  }

  put(record: IdempotencyRecord): void {
    this.records.set(record.eventId, record);
  }

  delete(eventId: string): void {
    this.records.delete(eventId);
  }
}
