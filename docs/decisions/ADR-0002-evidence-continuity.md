# 0002 · Review continuity and conflicting evidence

Decision on swarm/lead/incident from 22a8d38. The existing [mission contract](../evidence-mission-contract.md) stays frozen, including the owner confirmation, packet format, worker roles, claim ceiling and evidence retention limits. No migration, tool, installer or new network access is required.

## Decisions

* Treat the opening failure as a historical report. Require an exact retained receipt above the retention floor with no conflicting identity at the same finish time. Recheck under the submission lock. If that fails the operator can still investigate manually. A newer unambiguous failure alone cannot resolve the earlier conflict.
* Show progress from retained tasks. A review can advise the operator. Only a qualifying report can verify a recorded action. Preserve the local evidence key and keyboard position as updates arrive, and remove stale controls when a task disappears.
* Exercise a gateway restart between analysis and review. Reconnect using the existing mission and compare task identities and charges before accepting continuity.
* Test the roles independently using synthetic workers. A shared inference backend cannot establish independence of judgment. Keep credentials and installed hosts outside this test.

## Ownership and dissent

Orchestrator owns sequencing and the decision record. Systems owns receipt validation. Security reviews it independently. UX owns browser behavior. Continuity owns the restart drill. Docs owns the public explanation. QA and Release assess the combined candidate independently. No dissent was raised on the frozen contracts.

## Rollback

Return the isolated deployment to its previous checkout with matching viewer assets and workers. Discard the test database. In a deployment where a conflicting opening might be present, leave model review disabled until the receipt check is restored. Never replace an enrolled host database with test data.
