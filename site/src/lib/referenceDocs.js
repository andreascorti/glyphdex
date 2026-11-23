const overrides = {
  '00-overview': 'Product overview',
  '02-architecture': 'Architecture',
  '03-note-model': 'Note model',
  '04-diagram-engine': 'Diagram engine',
  '05-search': 'Search',
  '06-agent-integration': 'Agent integration',
  '08-homepage-and-tasks': 'Home and tasks',
  '09-export-backends': 'Export formats',
  '10-editor': 'Editor',
  '11-links-and-backlinks': 'Links and backlinks',
  '12-requirements': 'Requirements and safety',
  '16-knowledge-graph-plan': 'Knowledge graph',
  '17-okf-plan': 'Open Knowledge Format',
  'README': 'History and plans',
  'readme': 'Feature overview and setup',
};

function humanize(value) {
  return value.replace(/^\d+-/, '').replaceAll('-', ' ')
    .replace(/\b[a-z]/g, (letter) => letter.toUpperCase())
    .replace(/\bMcp\b/g, 'MCP').replace(/\bOkf\b/g, 'OKF').replace(/\bGpui\b/g, 'GPUI').replace(/\bSqlite\b/g, 'SQLite')
    .replace(/\bUi\b/g, 'UI').replace(/\bSvg\b/g, 'SVG').replace(/\bMvp\b/g, 'MVP')
    .replace(/\bAdf\b/g, 'ADF').replace(/\bHttp\b/g, 'HTTP').replace(/\bDe3\b/g, 'DE3');
}

export function referenceTitle(slug) {
  const parts = slug.split('/');
  const name = parts.at(-1);
  return overrides[slug] ?? overrides[name] ?? humanize(name);
}

// This allowlist keeps the public site focused on current product, technical,
// and user-facing integration docs. Plans and internal project records stay in docs/.
export const referenceGroups = [
  {
    title: 'Product and usage',
    documents: ['00-overview', 'product/08-homepage-and-tasks', 'product/12-requirements'],
  },
  {
    title: 'Technical reference',
    documents: [
      'technical/02-architecture',
      'technical/03-note-model',
      'technical/04-diagram-engine',
      'technical/05-search',
      'technical/10-editor',
      'technical/11-links-and-backlinks',
    ],
  },
  {
    title: 'Integrations and export',
    documents: [
      'integrations/06-agent-integration',
      'integrations/09-export-backends',
      'integrations/16-knowledge-graph-plan',
      'integrations/17-okf-plan',
    ],
  },
];

export const referenceDocuments = referenceGroups.flatMap(({ documents }) => documents);
