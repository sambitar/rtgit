# The project map is informational and human-approved

The project map is a single committed artifact of typed relations over the same resource identifiers claims use; any participant may propose a relation, but only a human participant with the `map.approve` capability can commit an approved or rejected status. The map is informational in v1 and never alters claim compatibility or dependency evaluation, because deriving coordination effects from it would create a second, implicit dependency system.

Consequences:

- AI and automation participants can contribute knowledge but cannot self-certify it.
- Map staleness and mistakes are visible to humans, not enforced by tools.
- Automatic map-driven inference can only arrive with an explicit protocol version bump.
