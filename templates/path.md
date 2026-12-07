# Learning path: {{ goal.goal.text() }}

{{ profile.details.name() }} · {{ goal.goal.kind().as_str() }} goal
{%- if !path.steps.is_empty() %} · {{ path.done }} of {{ path.steps.len() }} steps done{% endif %}
{%- if let Some(next) = path.next() %} · Next: {{ next }}{% endif %}

{% for step in path.steps -%}
{{ loop.index }}. [{% if step.done %}x{% else %} {% endif %}] **{{ step.skill.name }}**
{%- if !step.skill.family.is_empty() %} ({{ step.skill.family }}){% endif %}: {{ step.have.as_str() }} → {{ step.need.as_str() }}, {% if let Some(child) = step.needed_for %}needed for {{ child }}{% else %}your goal needs it{% endif %}
{%- if step.shared %}; shared with another goal{% endif %}
{% else -%}
No saved path yet: create it on the profile page.
{% endfor -%}
