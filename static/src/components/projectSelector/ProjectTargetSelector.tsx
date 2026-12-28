import { useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useLocation, useNavigate } from 'react-router-dom';
import { isFusedPath, isMergedPath, keepScoringInScope, useDbProjectTarget, withoutPlanningParams } from '../../hooks/useUrlState';
import { useMergedProjects, useMergedTargets } from '../../hooks/useDatabases';
import {
  buildProjectTargetNavigation,
  projectNavigationKey,
  type NavigationProject,
  type NavigationTarget,
} from './projectTargetNavigation';
import { useDisplayPreferences } from '../../hooks/useDisplayPreferences';
import ProjectTreeOption from './ProjectTreeOption';
import ProjectFamilyOption from './ProjectFamilyOption';
import { useCurrentPlan, usePlans } from '../header/useCurrentPlan';
import { plansWaitingForFrames } from '../director/waitingPlans';
import { listNames } from '../director/listNames';
import NewPlanDialog from '../director/NewPlanDialog';
import { useAccess } from '../../auth/access';
import { fusedMatches, fusedStateOf, rigNames, useFusedProjects } from '../fusion/fusedProjects';
import { fusedProjectHref } from '../fusion/fusionKeys';

export default function ProjectTargetSelector() {
  const {
    dbId,
    projectId: selectedProjectId,
    targetId: selectedTargetId,
    setDbProjectTarget,
  } = useDbProjectTarget();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const location = useLocation();
  const plans = usePlans();
  const { data: fused } = useFusedProjects();
  // A fused project belongs to no database, so its page has its own address.
  const openFused = isFusedPath(location.pathname)
    ? fused?.find(({ project }) => project.id === new URLSearchParams(location.search).get('id')) ?? null
    : null;
  const currentPlan = useCurrentPlan();
  // Only a live Planning answers a workspace; with it off the page says so.
  const onPlan = location.pathname === '/plan' && plans.enabled;
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const optionsRef = useRef<HTMLDivElement>(null);
  const revealedSelectionRef = useRef(false);
  const searchExpansionSeedRef = useRef<string | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const { canWrite } = useAccess();
  const [creatingPlan, setCreatingPlan] = useState(false);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const [expandedProjects, setExpandedProjects] = useState<Set<string>>(new Set());
  const [search, setSearch] = useState('');
  const [relativeNow, setRelativeNow] = useState(Date.now);
  // How the list is organized — by activity or by database — set in
  // Settings → Review and stored in this browser.
  const { projectPickerGrouping } = useDisplayPreferences();

  const { data: projects, databases, isLoading: projectsLoading, isError: projectsIncomplete } = useMergedProjects();
  const {
    data: targets,
    isLoading: targetsLoading,
    isError: targetsError,
  } = useMergedTargets();

  const navigation = useMemo(
    () =>
      buildProjectTargetNavigation({
        projects,
        targets,
        databases: databases ?? [],
        search,
        relativeNow,
        grouping: projectPickerGrouping,
      }),
    [projects, targets, databases, search, relativeNow, projectPickerGrouping]
  );

  useEffect(() => {
    const timer = window.setInterval(() => setRelativeNow(Date.now()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    const closePicker = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setPickerOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && pickerOpen) {
        setPickerOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener('pointerdown', closePicker);
    document.addEventListener('keydown', closeOnEscape);
    return () => {
      document.removeEventListener('pointerdown', closePicker);
      document.removeEventListener('keydown', closeOnEscape);
    };
  }, [pickerOpen]);

  useEffect(() => {
    if (pickerOpen) searchRef.current?.focus();
  }, [pickerOpen]);

  // Opening the picker lands on the current selection, not the top of the
  // list. The selected row is the one carrying aria-current; a selected
  // target's row mounts only after its targets load, so this waits on the
  // navigation model and scrolls once per open.
  useEffect(() => {
    // No database in scope means the current row is "Choose a project" at the
    // very top, which needs no scrolling to be seen.
    if (!pickerOpen || dbId === null) {
      revealedSelectionRef.current = false;
      return;
    }
    if (revealedSelectionRef.current) return;
    const current = optionsRef.current?.querySelector<HTMLElement>('[aria-current="true"]');
    if (!current) return;
    revealedSelectionRef.current = true;
    // jsdom has no layout, so guard for tests and older embedded webviews.
    current.scrollIntoView?.({ block: 'center' });
  }, [pickerOpen, dbId, navigation, targetsLoading]);

  // Seed expansion once for each search, and once more if target rows finish
  // loading after the user starts typing. Explicit state owns expansion after
  // that, so the user can collapse a search result without it reopening.
  useEffect(() => {
    if (!navigation.normalizedSearch) {
      searchExpansionSeedRef.current = null;
      return;
    }
    const seed = `${navigation.normalizedSearch}:${targetsLoading ? 'loading' : 'ready'}`;
    if (searchExpansionSeedRef.current === seed) return;
    searchExpansionSeedRef.current = seed;
    setExpandedProjects((current) => {
      const next = new Set(current);
      for (const key of navigation.matchingTargetProjectKeys) next.add(key);
      return next;
    });
  }, [navigation, targetsLoading]);

  const selectedProject = projects.find(
    (project) => project.db_id === dbId && project.id === selectedProjectId
  );
  const selectedDatabase = databases?.find((database) => database.id === dbId);

  // On the Library or the Sky the picker is the way into review: a choice
  // there opens Images for it. In a workspace it opens that project's
  // workspace. On a scoped view it just moves scope.
  const scopeTo = (db: string | null, project: number | null, target: number | null) => {
    // In a workspace, choosing a project opens that project's workspace.
    if (onPlan && db !== null && project !== null) {
      const scope = withoutPlanningParams(location.search);
      scope.set('db', db); scope.set('project', String(project));
      if (target === null) scope.delete('target'); else scope.set('target', String(target));
      keepScoringInScope(location.search, scope);
      navigate(plans.hrefFor(plans.planFor(db, project) ?? `${db}:${project}`, scope));
      return;
    }
    if (isMergedPath(location.pathname) && db !== null) {
      const next = withoutPlanningParams(location.search);
      next.set('db', db);
      if (project === null) next.delete('project'); else next.set('project', String(project));
      if (target === null) next.delete('target'); else next.set('target', String(target));
      keepScoringInScope(location.search, next);
      navigate(`/grid?${next}`);
    } else {
      setDbProjectTarget(db, project, target);
    }
  };

  const chooseProject = (nextDbId: string | null, nextProjectId: number | null) => {
    scopeTo(nextDbId, nextProjectId, null);
    setPickerOpen(false);
    setSearch('');
  };

  const chooseTarget = (target: NavigationTarget) => {
    scopeTo(target.db_id, target.project_id, target.id);
    setPickerOpen(false);
    setSearch('');
  };

  const toggleKey = (key: string) => {
    setExpandedProjects((current) => {
      const next = new Set(current);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const openPicker = () => {
    setPickerOpen((open) => {
      const next = !open;
      if (next && selectedProject) {
        // A project shot by several rigs opens as its family row.
        const family = navigation.familyOf(selectedProject);
        setExpandedProjects((current) => {
          const expanded = new Set(current).add(projectNavigationKey(selectedProject));
          if (family) expanded.add(family.key);
          return expanded;
        });
      }
      return next;
    });
  };

  const retryTargets = () => {
    queryClient.invalidateQueries({
      predicate: (query) =>
        query.queryKey[0] === 'db' && query.queryKey[2] === 'target-navigation',
    });
  };

  // The trigger names the whole: the plan in a workspace, else the project,
  // with its rig count when several rigs shoot it or its database when one
  // does (project names repeat across catalogs). The rig and target switcher
  // beside it names the part.
  const selectedFamily = selectedProject ? navigation.familyOf(selectedProject) : null;
  const workspacePlan = onPlan ? currentPlan.current : null;
  const scopeLabel = projectsLoading
    ? 'Loading projects…'
    : openFused?.project.name ??
      workspacePlan?.project.name ??
      selectedProject?.display_name ??
      (selectedDatabase ? 'All projects' : 'Choose project or target');
  const scopeDatabase = projectsLoading
    ? null
    : openFused
      ? `Fused · ${openFused.project.members.length} rigs`
    : workspacePlan
      ? (() => {
          // Count the rigs the switcher can show: links with a project row.
          const rigs = workspacePlan.links.filter((link) => link.source_row_id !== null);
          return rigs.length > 1 ? `${rigs.length} rigs` : rigs[0]?.catalog_name ?? 'no database';
        })()
      : selectedFamily
        ? `${selectedFamily.members.length} rigs`
        : selectedProject?.db_name ?? selectedDatabase?.name ?? null;
  // The list above has projects with frames. A plan on no rig, or activated
  // on a rig with no frame yet, opens its workspace from below it instead.
  const waiting = useMemo(() => {
    const listed = new Set(projects.map((project) => `${project.db_id}:${project.id}`));
    return plansWaitingForFrames(plans.rows, listed, projectsIncomplete, search);
  }, [projects, plans.rows, projectsIncomplete, search]);

  const shownFused = (fused ?? []).filter((summary) => fusedMatches(summary, search));

  const renderProject = (project: NavigationProject) => {
    const family = navigation.familyOf(project);
    // Grouped by activity the model hands over one member per family, and
    // that member stands for every rig. Grouped by database each rig keeps
    // its own row and only names the others.
    if (family && projectPickerGrouping !== 'database') {
      return (
        <ProjectFamilyOption
          key={family.key}
          family={family}
          targetsFor={navigation.targetsForProject}
          targetsLoading={targetsLoading}
          targetsError={targetsError}
          expanded={expandedProjects.has(family.key)}
          selectedDbId={dbId}
          selectedProjectId={selectedProjectId}
          selectedTargetId={selectedTargetId}
          relativeNow={relativeNow}
          onToggle={() => toggleKey(family.key)}
          onChooseProject={(member) => chooseProject(member.db_id, member.id)}
          onChooseTarget={chooseTarget}
        />
      );
    }
    return (
      <ProjectTreeOption
        key={projectNavigationKey(project)}
        project={project}
        targets={navigation.targetsForProject(project)}
        targetsLoading={targetsLoading}
        targetsError={targetsError}
        expanded={expandedProjects.has(projectNavigationKey(project))}
        selectedDbId={dbId}
        selectedProjectId={selectedProjectId}
        selectedTargetId={selectedTargetId}
        relativeNow={relativeNow}
        alsoOn={family ? family.members.filter((member) => member !== project).map((member) => member.db_name) : []}
        onToggle={() => toggleKey(projectNavigationKey(project))}
        onChooseProject={() => chooseProject(project.db_id, project.id)}
        onChooseTarget={chooseTarget}
      />
    );
  };

  return (
    <div ref={rootRef} className="project-target-selector compact combined-selector">
      <div className="selector-group compact selector-picker">
        <label id="scope-select-label" htmlFor="scope-select">
          Project / target:
        </label>
        <button
          ref={triggerRef}
          id="scope-select"
          type="button"
          className="compact-select selector-trigger"
          aria-labelledby="scope-select-label scope-select"
          aria-haspopup="dialog"
          aria-expanded={pickerOpen}
          disabled={projectsLoading}
          onClick={openPicker}
        >
          <span className="selector-trigger-scope">
            <span>{scopeLabel}</span>
            {scopeDatabase && <small>{scopeDatabase}</small>}
          </span>
          <span aria-hidden="true">▾</span>
        </button>

        {pickerOpen && (
          <div
            className="selector-popover combined-selector-popover"
            role="dialog"
            aria-label="Choose a project or target"
          >
            <input
              ref={searchRef}
              type="search"
              className="selector-search"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder="Type to find a project or target"
              aria-label="Search projects or targets"
            />
            {targetsError && (
              <div className="selector-load-error" role="alert">
                <span>Some targets could not be loaded.</span>
                <button type="button" onClick={retryTargets}>
                  Retry
                </button>
              </div>
            )}
            <div ref={optionsRef} className="selector-options" aria-label="Projects and targets">
              {plans.enabled && canWrite && (
                <button
                  type="button"
                  className="selector-option selector-new-plan"
                  onClick={() => { setPickerOpen(false); setSearch(''); triggerRef.current?.focus(); setCreatingPlan(true); }}
                >
                  <span>New plan...</span>
                  <small>Name it, then choose a target</small>
                </button>
              )}
              <button
                type="button"
                className="selector-option"
                aria-current={dbId === null ? 'true' : undefined}
                onClick={() => chooseProject(null, null)}
              >
                <span>Choose a project</span>
                <small>Show all databases</small>
              </button>
              {navigation.matchingDatabases.map((database) => (
                <button
                  key={`${database.id}:all`}
                  type="button"
                  className="selector-option"
                  aria-current={
                    dbId === database.id && selectedProjectId === null ? 'true' : undefined
                  }
                  onClick={() => chooseProject(database.id, null)}
                >
                  <span>All projects</span>
                  <small>{database.name}</small>
                </button>
              ))}

              {shownFused.length > 0 && (
                <section className="selector-option-group" aria-label="Fused projects">
                  <div className="selector-group-heading">
                    <span>Fused projects</span>
                    <span>{shownFused.length}</span>
                  </div>
                  {shownFused.map((summary) => (
                    <button
                      key={summary.project.id}
                      type="button"
                      className="selector-option"
                      aria-current={openFused === summary ? 'true' : undefined}
                      onClick={() => { setPickerOpen(false); setSearch(''); navigate(fusedProjectHref(summary.project.id)); }}
                    >
                      <span>{summary.project.name}</span>
                      <small>{rigNames(summary.project).join(' + ')} · {fusedStateOf(summary).label}</small>
                    </button>
                  ))}
                </section>
              )}

              {navigation.projectGroups.map((group) => (
                <section
                  key={group.id}
                  className={`selector-option-group ${group.id === 'recent' ? 'is-recent' : ''}`}
                  aria-label={group.label}
                >
                  <div className="selector-group-heading">
                    <span>{group.label}</span>
                    <span>{group.projects.length}</span>
                  </div>
                  {group.projects.map(renderProject)}
                </section>
              ))}

              {navigation.archivedProjects.length > 0 && (
                <details
                  className="selector-archive"
                  open={archiveOpen || Boolean(search)}
                  onToggle={(event) => setArchiveOpen(event.currentTarget.open)}
                >
                  <summary>
                    Archived projects <span>{navigation.archivedProjects.length}</span>
                  </summary>
                  {navigation.archivedProjects.map(renderProject)}
                </details>
              )}

              {waiting.length > 0 && (
                <section className="selector-option-group" aria-label="Plans waiting for frames">
                  <div className="selector-group-heading">
                    <span>Plans waiting for frames</span>
                    <span>{waiting.length}</span>
                  </div>
                  {waiting.map(({ row, rigs }) => (
                    <button
                      key={row.project.id}
                      type="button"
                      className="selector-option"
                      aria-current={workspacePlan?.project.id === row.project.id ? 'true' : undefined}
                      onClick={() => { setPickerOpen(false); setSearch(''); navigate(plans.hrefFor(row)); }}
                    >
                      <span>{row.project.name}</span>
                      <small>{rigs.length > 0 ? `No frames on ${listNames(rigs.map((link) => link.catalog_name))}` : 'Not on any rig'}</small>
                    </button>
                  ))}
                </section>
              )}

              {navigation.projectGroups.length === 0 && waiting.length === 0 && shownFused.length === 0 &&
                navigation.archivedProjects.length === 0 &&
                navigation.matchingDatabases.length === 0 && (
                  <p className="selector-empty">No projects or targets match.</p>
                )}
            </div>
          </div>
        )}
      </div>
      {creatingPlan && <NewPlanDialog onClose={() => setCreatingPlan(false)} />}
    </div>
  );
}
