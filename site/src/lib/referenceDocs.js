const sourceFiles = Object.keys(import.meta.glob('../../../docs/**/*.md'));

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
  '14-brand-assets': 'Brand assets',
  '16-knowledge-graph-plan': 'Knowledge graph',
  '17-okf-plan': 'Open Knowledge Format',
  '18-graph-mapping': 'Graph mapping',
  '19-meeting-notes-plan': 'Meeting notes plan',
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
  if (overrides[slug]) return overrides[slug];
  const parts = slug.split('/');
  const name = parts.at(-1);
  if (parts[0] === 'adr') return `ADR ${name.slice(0, 4)} — ${humanize(name.slice(5))}`;
  if (parts[0] === 'history' && parts[1] === 'research') return `Research — ${humanize(name)}`;
  if (parts[0] === 'history') return `History — ${humanize(name)}`;
  return humanize(name);
}

export const referenceDocuments = sourceFiles
  .map((path) => path.split('/docs/').at(-1).replace(/\.md$/, ''))
  .sort((a, b) => a.localeCompare(b, 'en', { numeric: true }));
