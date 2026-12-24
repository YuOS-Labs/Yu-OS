---
applyTo: "yuos-sdk/python/**/*.py"
---

# Python Apps and SDK

- Read `docs/app-development.md`; App implementations use
  the owning guides in the external `yuos-app` repository.
- Keep `app.json` operation args, dependencies, and `permissions` aligned with
  `main.py` behavior. Declare only the permissions the App uses.
- Validate untrusted input before using it.
- Apps do not import provider SDKs or own model credentials. Use the Yu OS
  SDK/agent gate.
- Do not manually edit generated SDK bindings; update the wire source and
  regenerate.

Validation:

```bash
PYTHONPATH=yuos-sdk/python/src \
  python3 -m pytest -q <affected-test-paths>
```
