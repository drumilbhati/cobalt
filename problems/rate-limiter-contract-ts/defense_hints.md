# Code Defense Hints

- Ask why `check(key, cost)` must not consume partial tokens when `cost > availableTokens`.
- Ask how longest-prefix matching works when multiple `setTier` rules share prefixes (e.g., `tenant:` vs `tenant:enterprise:`).
- Ask what happens to `remaining` and `retryAfterMs` if `cost > quota.capacity`.
