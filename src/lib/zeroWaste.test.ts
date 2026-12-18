import { describe, expect, it } from 'vitest';
import type { QuotaWindow } from './types';
import { projectZeroWaste, subscriptionDeadline } from './zeroWaste';

const now = Date.parse('2026-12-17T12:00:00Z');
const hour = 3_600_000;

function window(overrides: Partial<QuotaWindow> = {}): QuotaWindow {
  return {
    id: 'session',
    label: 'Session',
    usedPercent: 50,
    resetsAt: new Date(now + 5 * hour).toISOString(),
    periodSeconds: 10 * 3600,
    format: 'percent',
    usedValue: null,
    limitValue: null,
    estimated: false,
    ...overrides,
  };
}

describe('Zero-Waste Calculator', () => {
  it('schedules a start time when the remaining allowance fits at the current burn rate', () => {
    // 5h elapsed, 80% used => 16%/h burn rate. 20% left needs 1.25h.
    const result = projectZeroWaste(window({ usedPercent: 80 }), now);
    expect(result.status).toBe('scheduled');
    expect(result.hoursNeeded).toBeCloseTo(1.25, 5);
    expect(result.startBy).toBeCloseTo(now + 3.75 * hour, -2);
  });

  it('tells you to start now when remaining allowance cannot be burned in time', () => {
    const result = projectZeroWaste(window({ usedPercent: 50 }), now);
    expect(result.status).toBe('startNow');
    expect(result.startBy).toBeLessThanOrEqual(now);
  });

  it('handles untouched, spent, and resetless windows', () => {
    expect(projectZeroWaste(window({ usedPercent: 0 }), now).status).toBe('startNow');
    expect(projectZeroWaste(window({ usedPercent: 100 }), now).status).toBe('spent');
    expect(projectZeroWaste(window({ usedPercent: 25, resetsAt: null }), now).status).toBe(
      'unknown',
    );
    expect(
      projectZeroWaste(
        window({ usedPercent: 25, resetsAt: new Date(now - hour).toISOString() }),
        now,
      ).status,
    ).toBe('unknown');
  });

  it('works for dollar quota windows using the same percentage math', () => {
    const result = projectZeroWaste(
      window({
        format: 'dollars',
        usedPercent: 80,
        usedValue: 8,
        limitValue: 10,
      }),
      now,
    );
    expect(result.status).toBe('scheduled');
  });

  it('grades subscription end dates by urgency', () => {
    expect(subscriptionDeadline('2026-12-16', now)?.tone).toBe('danger');
    expect(subscriptionDeadline('2026-12-19', now)?.tone).toBe('warning');
    expect(subscriptionDeadline('2027-01-30', now)?.tone).toBe('positive');
    expect(subscriptionDeadline('', now)).toBeNull();
  });
});
