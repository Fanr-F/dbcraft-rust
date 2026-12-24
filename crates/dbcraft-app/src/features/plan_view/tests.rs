use super::*;
use dbcraft_plan::{parse_cost, parse_missing_indexes};

#[test]
fn parses_missing_index_suggestions() {
    let xml = r#"<?xml version="1.0"?>
    <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
      <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
               EstimateRows="2" EstimatedTotalSubtreeCost="0.01" />
        <MissingIndexes>
          <MissingIndexGroup Impact="87.25">
            <MissingIndex Database="[fanr]" Schema="[dbo]" Table="[orders]">
              <ColumnGroup Usage="EQUALITY">
                <Column Name="[user_id]" ColumnId="2" />
                <Column Name="[state]" ColumnId="3" />
              </ColumnGroup>
              <ColumnGroup Usage="INEQUALITY">
                <Column Name="[created_at]" ColumnId="4" />
              </ColumnGroup>
              <ColumnGroup Usage="INCLUDE">
                <Column Name="[total]" ColumnId="5" />
              </ColumnGroup>
            </MissingIndex>
          </MissingIndexGroup>
        </MissingIndexes>
      </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
    </ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    assert_eq!(view.missing_indexes.len(), 1);
    let index = &view.missing_indexes[0];
    assert_eq!(index.table_label(), "fanr.dbo.orders");
    assert_eq!(index.key_columns(), vec!["user_id", "state", "created_at"]);
    assert_eq!(index.include, vec!["total".to_string()]);
    assert_eq!(index.impact(), Some(87.25));
    assert_eq!(
        index.create_sql(),
        "CREATE NONCLUSTERED INDEX [IX_dbo_orders_user_id_state_created_at] ON [fanr].[dbo].[orders] ([user_id], [state], [created_at]) INCLUDE ([total]);"
    );
    assert_eq!(
        index.column_groups_text(),
        "EQUALITY: user_id, state · INEQUALITY: created_at · INCLUDE: total"
    );
}

#[test]
fn parses_multiple_showplan_documents_from_a_procedure() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
      <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
             EstimateRows="2" EstimatedTotalSubtreeCost="0.01" />
    </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>
    <ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
      <RelOp NodeId="0" PhysicalOp="Table Insert" LogicalOp="Insert"
             EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
    </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let details: Vec<String> = view
        .snarl
        .nodes()
        .map(|node| node.detail.clone())
        .collect();
    assert_eq!(details.len(), 2);
    assert!(details.iter().any(|detail| detail.contains("Clustered Index Scan")));
    assert!(details.iter().any(|detail| detail.contains("Table Insert")));
    assert_eq!(view.roots.len(), 2);
}

#[test]
fn missing_index_without_key_columns_is_ignored() {
    let xml = r#"<ShowPlanXML><MissingIndexes>
        <MissingIndexGroup Impact="10">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[t]">
            <ColumnGroup Usage="INCLUDE"><Column Name="[x]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup>
    </MissingIndexes></ShowPlanXML>"#;
    let mut view = PlanView::from_rows(&[vec![
        DbValue::Integer(1),
        DbValue::Integer(0),
        DbValue::Integer(0),
        DbValue::Text("SCAN t".into()),
    ]]);
    view.missing_indexes = parse_missing_indexes(xml);
    assert!(view.missing_indexes.is_empty());
}

#[test]
fn exports_plan_as_svg_with_escaped_text() {
    let rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH <orders> & \"x\" (cost=1.25)".into()),
        ],
    ];
    let view = PlanView::from_rows(&rows);
    let svg = view.to_svg();
    assert!(svg.starts_with("<?xml version=\"1.0\""));
    assert!(svg.contains("</svg>"));
    assert!(svg.contains("SCAN users"));
    assert!(svg.contains("SEARCH &lt;orders&gt; &amp; &quot;x&quot;"));
    assert!(svg.contains("<path d=\"M "));
    assert!(svg.contains("marker-end=\"url(#plan-arrow)\""));
    assert!(svg.contains("100%"));
    assert_eq!(svg.matches("<rect x=").count(), 2);
}

#[test]
fn reads_extra_mssql_actual_counters_and_estimates() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
      <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
             EstimateRows="10" EstimateCPU="0.001" EstimateIO="0.02"
             EstimatedTotalSubtreeCost="0.021">
        <RunTimeInformation>
          <RunTimeCountersPerThread Thread="0" ActualRows="8" ActualRowsRead="9"
                                    ActualElapsedms="4" ActualCPUms="2" ActualExecutions="1"
                                    ActualLogicalReads="12" ActualPhysicalReads="3" />
        </RunTimeInformation>
      </RelOp>
    </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let detail = &view.snarl.nodes().next().unwrap().detail;
    assert!(detail.contains("est cpu: 0.001"));
    assert!(detail.contains("est io: 0.02"));
    assert!(detail.contains("actual rows: 8"));
    assert!(detail.contains("rows read: 9"));
    assert!(detail.contains("actual time: 4 ms"));
    assert!(detail.contains("cpu: 2 ms"));
    assert!(detail.contains("logical reads: 12"));
    assert!(detail.contains("physical reads: 3"));
}

#[test]
fn compares_a_plan_with_the_previous_snapshot() {
    let before = PlanView::from_rows(&[
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users (cost=1.0)".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH old_idx (cost=0.2)".into()),
        ],
    ]);
    let snapshot = before.snapshot();
    assert!(before.compare(&snapshot).is_unchanged());

    let mut after = PlanView::from_rows(&[
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users (cost=1.5)".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH new_idx (cost=0.1)".into()),
        ],
    ]);
    let comparison = after.compare(&snapshot);
    assert_eq!(comparison.previous_total, Some(1.0));
    assert_eq!(comparison.current_total, Some(1.5));
    assert_eq!(comparison.added, vec!["SEARCH new_idx (cost=0.1)".to_string()]);
    assert_eq!(
        comparison.removed,
        vec!["SEARCH old_idx (cost=0.2)".to_string()]
    );
    assert_eq!(
        comparison.cost_changes,
        vec![("SCAN users (cost=1.5)".to_string(), 1.0, 1.5)]
    );

    after.set_comparison(Some(comparison));
    assert!(after.comparison.is_some());
}

#[test]
fn filters_nodes_by_cost_threshold() {
    let rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users (cost=1.50)".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH orders USING INDEX (cost=0.05)".into()),
        ],
    ];
    let mut view = PlanView::from_rows(&rows);
    // Thresholds are percentages: root 100%, child ~3.3%.
    view.min_cost = 5.0;
    view.apply_search();
    assert!(view.def_matches(&view.defs[0]));
    assert!(!view.def_matches(&view.defs[1]));
    assert!(!view.tree_visible(2));
    assert_eq!(view.snarl.nodes().filter(|node| node.dimmed).count(), 1);
    assert!(view.def_matches_id(1));
    view.min_cost = 0.0;
    view.apply_search();
    assert!(view.tree_visible(2));
    assert_eq!(view.snarl.nodes().filter(|node| node.dimmed).count(), 0);
}

#[test]
fn parses_mssql_predicates_seeks_output_and_plan_info() {
    let xml = r#"<?xml version="1.0"?>
    <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
      <BatchSequence><Batch><Statements><StmtSimple><QueryPlan DegreeOfParallelism="4"
          CompileTime="7" CompileCPU="5" CompileMemory="128">
        <MemoryGrantInfo SerialRequiredMemory="512" SerialDesiredMemory="1024"
                         GrantedMemory="2048" MaxUsedMemory="1536" />
        <QueryTimeStats CpuTime="3" ElapsedTime="8" />
        <RelOp NodeId="0" PhysicalOp="Clustered Index Seek"
               LogicalOp="Clustered Index Seek" EstimateRows="1"
               EstimatedTotalSubtreeCost="0.01">
          <OutputList>
            <ColumnReference Column="[id]" />
            <ColumnReference Column="[name]" />
          </OutputList>
          <SeekPredicates>
            <SeekPredicateNew>
              <SeekKeys>
                <Prefix ScanType="EQ">
                  <RangeColumns>
                    <ColumnReference Column="[id]" />
                  </RangeColumns>
                  <RangeExpressions>
                    <ScalarOperator ScalarString="(4)" />
                  </RangeExpressions>
                </Prefix>
              </SeekKeys>
            </SeekPredicateNew>
          </SeekPredicates>
          <Predicate>
            <ScalarOperator ScalarString="[status]=('active')">
              <Identifier>status</Identifier>
            </ScalarOperator>
          </Predicate>
        </RelOp>
        <WaitStats>
          <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
        </WaitStats>
      </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
    </ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let detail = &view.snarl.nodes().next().unwrap().detail;
    assert!(detail.contains("predicate: [status]=('active')"));
    assert!(detail.contains("seek: [id] = (4)"));
    assert!(detail.contains("output: [id], [name]"));
    assert!(view.info.iter().any(|line| line == "DOP: 4"));
    assert!(
        view.info
            .iter()
            .any(|line| line.contains("memory: granted 2048 KB"))
    );
    assert!(
        view.info
            .iter()
            .any(|line| line.contains("compile 7 ms"))
    );
    assert!(
        view.info
            .iter()
            .any(|line| line.contains("cpu 3 ms · elapsed 8 ms"))
    );
    assert!(
        view.info
            .iter()
            .any(|line| line.contains("wait: SOS_SCHEDULER_YIELD 12 ms ×3"))
    );
}

#[test]
fn reads_mssql_relop_object_table_and_index() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
      <RelOp NodeId="0" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
             EstimateRows="1" EstimatedTotalSubtreeCost="0.003">
        <IndexScan>
          <Object Database="[fanr]" Schema="[dbo]" Table="[users]"
                  Index="[PK_users]" IndexKind="Clustered" />
        </IndexScan>
      </RelOp>
    </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let detail = &view.snarl.nodes().next().unwrap().detail;
    assert!(detail.contains("object: dbo.users · index: PK_users"));
}

#[test]
fn builds_nodes_from_mysql_json() {
    let json = r#"{
        "query_block": {
            "select_id": 1,
            "cost_info": { "query_cost": "1.20" },
            "nested_loop": [
                { "table": {
                    "table_name": "users",
                    "access_type": "ALL",
                    "rows_examined_per_scan": 2,
                    "cost_info": { "read_cost": "0.25" }
                }},
                { "table": {
                    "table_name": "orders",
                    "access_type": "ref",
                    "key": "idx_user",
                    "rows_examined_per_scan": 1
                }}
            ]
        }
    }"#;
    let view = PlanView::from_mysql_json(json).unwrap();
    assert_eq!(view.node_count, 3);
    assert_eq!(view.snarl.wires().count(), 2);
    assert_eq!(view.total_cost, Some(1.2));
    assert!(
        view.summary_items()
            .iter()
            .any(|(label, value)| label == "查询代价" && value == "1.20")
    );
    let scan = view
        .defs
        .iter()
        .find(|def| def.operation == "Table Scan")
        .expect("ALL access type becomes Table Scan");
    assert_eq!(scan.object.as_deref(), Some("users"));
    assert_eq!(scan.estimated_rows, Some(2.0));
}

#[test]
fn builds_nodes_from_mssql_showplan_xml() {
    let xml = r#"<?xml version="1.0"?>
    <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
      <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
               EstimateRows="2" EstimatedTotalSubtreeCost="0.01">
          <RelOp NodeId="1" PhysicalOp="Clustered Index Scan"
                 LogicalOp="Clustered Index Scan" EstimateRows="2">
            <OutputList />
          </RelOp>
          <RelOp NodeId="2" PhysicalOp="Clustered Index Seek"
                 LogicalOp="Clustered Index Seek" EstimateRows="1" />
        </RelOp>
      </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
    </ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    assert_eq!(view.node_count, 3);
    assert_eq!(view.snarl.wires().count(), 2);
}

#[test]
fn adds_actual_counters_to_mssql_nodes() {
    let xml = r#"<?xml version="1.0"?>
    <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
      <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
               EstimateRows="2" EstimatedTotalSubtreeCost="0.01" Parallel="1">
          <RunTimeInformation>
            <RunTimeCountersPerThread Thread="0" ActualRows="2" ActualExecutions="1"
                                      ActualTotalTime="0.04" />
          </RunTimeInformation>
        </RelOp>
      </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
    </ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let detail = view.snarl.nodes().next().unwrap().detail.clone();
    assert!(detail.contains("actual rows: 2"));
    assert!(detail.contains("actual time: 0.04 ms"));
    assert!(detail.contains("parallel"));
}

#[test]
fn builds_nodes_from_mysql_explain_analyze() {
    let text = "-> Nested loop inner join  (cost=0.70 rows=1) (actual time=0.065..0.072 rows=1 loops=1)\n    -> Filter: (o.user_id = u.id)  (cost=0.35 rows=1) (actual time=0.020..0.025 rows=1 loops=1)\n        -> Table scan on o  (cost=0.35 rows=1) (actual time=0.012..0.020 rows=1 loops=1)\n    -> Single-row index lookup on u using PRIMARY (id=o.user_id)  (cost=0.35 rows=1) (actual time=0.010..0.011 rows=1 loops=1)\n";
    let view = PlanView::from_mysql_analyze(text).unwrap();
    assert_eq!(view.node_count, 4);
    assert_eq!(view.snarl.wires().count(), 3);
    let details: Vec<String> = view.snarl.nodes().map(|node| node.detail.clone()).collect();
    assert!(
        details
            .iter()
            .any(|detail| detail.starts_with("Nested loop"))
    );
    assert!(
        details
            .iter()
            .any(|detail| detail.contains("actual time=0.010..0.011"))
    );
}

#[test]
fn builds_nodes_from_sqlite_rows() {
    let rows = vec![
        vec![
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users".into()),
        ],
        vec![
            DbValue::Integer(6),
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Text("SEARCH orders USING INDEX".into()),
        ],
    ];
    let view = PlanView::from_rows(&rows);
    assert_eq!(view.node_count, 2);
    assert_eq!(view.snarl.wires().count(), 1);
}

#[test]
fn parses_plan_cost_markers() {
    assert_eq!(parse_cost("scan\ncost: 0.2500"), Some(0.25));
    assert_eq!(parse_cost("Nested loop (cost=1.20 rows=1)"), Some(1.2));
    assert_eq!(parse_cost("SCAN users"), None);
}

#[test]
fn search_marks_matching_nodes_and_filters_tree() {
    let rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH orders USING INDEX".into()),
        ],
    ];
    let mut view = PlanView::from_rows(&rows);
    view.search = "orders".into();
    view.apply_search();
    assert!(view.tree_visible(1));
    assert!(view.tree_visible(2));
    assert!(view.snarl.nodes().any(|node| node.matched));
    view.search = "missing".into();
    view.apply_search();
    assert!(!view.tree_visible(1));
}

#[test]
fn splits_mssql_batch_statements_without_semicolons() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="SELECT TOP 1 * FROM sys.objects"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
               EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
      </QueryPlan></StmtSimple>
      <StmtSimple StatementText="SELECT TOP 1 * FROM sys.tables"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Table Scan" LogicalOp="Table Scan"
               EstimateRows="2" EstimatedTotalSubtreeCost="0.02" />
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let parts = PlanView::mssql_statement_plans(xml);
    assert_eq!(parts.len(), 2, "each top-level StmtSimple must be one plan");
    assert_eq!(
        parts[0].statement_text.as_deref(),
        Some("SELECT TOP 1 * FROM sys.objects")
    );
    assert_eq!(
        parts[1].statement_text.as_deref(),
        Some("SELECT TOP 1 * FROM sys.tables")
    );
    let first = parts[0].result.as_ref().unwrap();
    let second = parts[1].result.as_ref().unwrap();
    assert_eq!(first.node_count(), 1);
    assert_eq!(second.node_count(), 1);
    let first_svg = first.to_svg();
    let second_svg = second.to_svg();
    assert!(first_svg.contains("Clustered Index Scan"));
    assert!(!first_svg.contains("Table Scan"));
    assert!(second_svg.contains("Table Scan"));
    assert!(!second_svg.contains("Clustered Index Scan"));
}

#[test]
fn decodes_xml_entities_in_mssql_statement_text() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="SELECT * FROM [dbo].[a]"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
      </QueryPlan></StmtSimple>
      <StmtSimple StatementText="&#xa;SELECT * FROM [dbo].[b] WHERE x &lt; 1 AND y &gt; 0 AND z &amp; 1 = 1"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let parts = PlanView::mssql_statement_plans(xml);
    assert_eq!(parts.len(), 2);
    assert_eq!(
        parts[0].statement_text.as_deref(),
        Some("SELECT * FROM [dbo].[a]")
    );
    assert_eq!(
        parts[1].statement_text.as_deref(),
        Some("SELECT * FROM [dbo].[b] WHERE x < 1 AND y > 0 AND z & 1 = 1")
    );
}

#[test]
fn keeps_mssql_stored_procedure_inner_statements_in_one_plan() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="EXEC dbo.p" StatementType="EXECUTE PROC">
        <StoredProc ProcName="dbo.p"><Statements>
          <StmtSimple StatementText="SELECT * FROM users"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                   EstimateRows="1" EstimatedTotalSubtreeCost="0.003" />
          </QueryPlan></StmtSimple>
          <StmtSimple StatementText="UPDATE users SET name = 'x'"><QueryPlan>
            <RelOp NodeId="1" PhysicalOp="Clustered Index Update" LogicalOp="Update"
                   EstimateRows="1" EstimatedTotalSubtreeCost="0.005" />
          </QueryPlan></StmtSimple>
        </Statements></StoredProc>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let parts = PlanView::mssql_statement_plans(xml);
    assert_eq!(parts.len(), 1, "stored procedure inner statements stay grouped");
    assert_eq!(parts[0].statement_text.as_deref(), Some("EXEC dbo.p"));
    let view = parts[0].result.as_ref().unwrap();
    assert_eq!(view.node_count(), 2);
    assert_eq!(view.roots.len(), 2);
    let svg = view.to_svg();
    assert!(svg.contains("Clustered Index Seek"));
    assert!(svg.contains("Clustered Index Update"));
}

#[test]
fn splits_multiple_mssql_showplan_documents() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="SELECT 1 FROM a"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>
    <ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="SELECT 2 FROM b"><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Index Seek" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let parts = PlanView::mssql_statement_plans(xml);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].statement_text.as_deref(), Some("SELECT 1 FROM a"));
    assert_eq!(parts[1].statement_text.as_deref(), Some("SELECT 2 FROM b"));
    assert!(parts[0].result.as_ref().unwrap().to_svg().contains("Table Scan"));
    assert!(parts[1].result.as_ref().unwrap().to_svg().contains("Index Seek"));
}

#[test]
fn preserves_missing_indexes_on_split_batch_statements() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementText="SELECT * FROM orders WHERE user_id = 1"><QueryPlan>
        <MissingIndexes><MissingIndexGroup Impact="88">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[orders]">
            <ColumnGroup Usage="EQUALITY"><Column Name="[user_id]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup></MissingIndexes>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
      </QueryPlan></StmtSimple>
      <StmtSimple StatementText="SELECT * FROM users WHERE email = 'a'"><QueryPlan>
        <MissingIndexes><MissingIndexGroup Impact="77">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[users]">
            <ColumnGroup Usage="EQUALITY"><Column Name="[email]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup></MissingIndexes>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let parts = PlanView::mssql_statement_plans(xml);
    assert_eq!(parts.len(), 2);
    let first = parts[0].result.as_ref().unwrap();
    let second = parts[1].result.as_ref().unwrap();
    assert_eq!(first.missing_indexes().len(), 1);
    assert_eq!(first.missing_indexes()[0].table_label(), "db.dbo.orders");
    assert_eq!(second.missing_indexes().len(), 1);
    assert_eq!(second.missing_indexes()[0].table_label(), "db.dbo.users");
}

fn rich_mssql_plan_xml() -> &'static str {
    r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.02" StatementEstRows="10">
        <QueryPlan DegreeOfParallelism="4" CompileTime="7" CompileCPU="5" CompileMemory="128">
          <MemoryGrantInfo SerialRequiredMemory="512" SerialDesiredMemory="1024"
                           GrantedMemory="2048" MaxUsedMemory="1024" />
          <QueryTimeStats CpuTime="3" ElapsedTime="8" />
          <MissingIndexes><MissingIndexGroup Impact="83.2">
            <MissingIndex Database="[fanr]" Schema="[dbo]" Table="[orders]">
              <ColumnGroup Usage="EQUALITY"><Column Name="[user_id]" /></ColumnGroup>
              <ColumnGroup Usage="INCLUDE"><Column Name="[total]" /></ColumnGroup>
            </MissingIndex>
          </MissingIndexGroup></MissingIndexes>
          <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                 EstimateRows="5" EstimatedTotalSubtreeCost="0.02" Parallel="1">
            <RelOp NodeId="1" PhysicalOp="Clustered Index Seek" LogicalOp="Index Seek"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01"
                   EstimateCPU="0.001" EstimateIO="0.002">
              <IndexScan>
                <Object Database="[fanr]" Schema="[dbo]" Table="[users]" Index="[PK_users]" />
              </IndexScan>
              <Warnings><PlanAffectingConvert ConvertIssue="Cardinality Estimate" /></Warnings>
              <RunTimeInformation>
                <RunTimeCountersPerThread Thread="0" ActualRows="5" ActualRowsRead="6"
                                          ActualElapsedms="4" ActualCPUms="2" ActualExecutions="1"
                                          ActualLogicalReads="12" ActualPhysicalReads="3" />
              </RunTimeInformation>
            </RelOp>
          </RelOp>
          <WaitStats>
            <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
          </WaitStats>
        </QueryPlan>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#
}

#[test]
fn mssql_cost_percent_uses_operator_own_cost() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
               EstimateRows="1" EstimatedTotalSubtreeCost="1.0">
          <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.5" />
          <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.3" />
        </RelOp>
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let percent = |operation: &str| {
        view.defs
            .iter()
            .find(|def| def.operation == operation)
            .and_then(|def| def.cost_percent)
            .unwrap()
    };
    assert!((percent("Nested Loops") - 20.0).abs() < 1e-6);
    assert!((percent("Clustered Index Scan") - 50.0).abs() < 1e-6);
    assert!((percent("Clustered Index Seek") - 30.0).abs() < 1e-6);

    let json = r#"{
        "query_block": {
            "select_id": 1,
            "cost_info": { "query_cost": "2.0" },
            "table": {
                "table_name": "users",
                "access_type": "ALL",
                "rows_examined_per_scan": 4,
                "cost_info": { "read_cost": "0.5" }
            }
        }
    }"#;
    let mysql = PlanView::from_mysql_json(json).unwrap();
    let table = mysql
        .defs
        .iter()
        .find(|def| def.object.as_deref() == Some("users"))
        .unwrap();
    assert!((table.cost_percent.unwrap() - 25.0).abs() < 1e-6);
}

#[test]
fn cost_threshold_filters_by_percent_not_absolute_cost() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
               EstimateRows="1" EstimatedTotalSubtreeCost="1.0">
          <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.5" />
          <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.05" />
        </RelOp>
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let mut view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let root_id = view
        .defs
        .iter()
        .find(|def| def.operation == "Nested Loops")
        .unwrap()
        .id;
    let scan_id = view
        .defs
        .iter()
        .find(|def| def.operation == "Clustered Index Scan")
        .unwrap()
        .id;
    let seek_id = view
        .defs
        .iter()
        .find(|def| def.operation == "Clustered Index Seek")
        .unwrap()
        .id;
    // Root own cost 45%, scan 50%, seek 5%.
    view.min_cost = 25.0;
    view.apply_search();
    assert!(view.tree_visible(root_id));
    assert!(view.tree_visible(scan_id));
    assert!(!view.tree_visible(seek_id));
    let node_dimmed = |view: &PlanView, id: i64| {
        view.snarl
            .nodes()
            .find(|node| node.id == id)
            .is_some_and(|node| node.dimmed)
    };
    assert!(!node_dimmed(&view, root_id));
    assert!(!node_dimmed(&view, scan_id));
    assert!(node_dimmed(&view, seek_id));

    view.select_node(seek_id);
    view.apply_search();
    assert!(view.tree_visible(seek_id));
    assert!(!node_dimmed(&view, seek_id));
}

#[test]
fn extracts_structured_node_fields_and_detail_panel() {
    let mut view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
    let root = view
        .defs
        .iter()
        .find(|def| def.operation == "Nested Loops")
        .unwrap();
    assert_eq!(root.logical_operation.as_deref(), Some("Inner Join"));
    assert_eq!(root.estimated_rows, Some(5.0));
    assert!(root.parallel);
    assert!((root.cost_percent.unwrap() - 50.0).abs() < 1e-6);

    let child = view
        .defs
        .iter()
        .find(|def| def.operation == "Clustered Index Seek")
        .unwrap();
    assert_eq!(child.logical_operation.as_deref(), Some("Index Seek"));
    assert_eq!(child.object.as_deref(), Some("dbo.users.PK_users"));
    assert_eq!(child.estimated_rows, Some(2.0));
    assert_eq!(child.actual_rows, Some(5.0));
    assert_eq!(child.effective_rows(), Some(5.0));
    assert_eq!(child.actual_time_ms, Some(4.0));
    assert_eq!(child.warnings, vec!["隐式转换影响计划".to_string()]);
    assert_eq!(view.warnings_count(), 1);

    view.select_node(child.id);
    let detail = view.selected_node_detail().unwrap();
    assert_eq!(detail.operation, "Clustered Index Seek");
    assert_eq!(detail.logical_operation.as_deref(), Some("Index Seek"));
    assert_eq!(detail.object.as_deref(), Some("dbo.users.PK_users"));
    assert_eq!(detail.rows, Some(5.0));
    assert_eq!(detail.actual_time_ms, Some(4.0));
    assert!(!detail.parallel);
    assert_eq!(detail.warnings, vec!["隐式转换影响计划".to_string()]);
    let field = |label: &str| {
        detail
            .fields
            .iter()
            .find(|(field_label, _)| field_label == label)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(field("逻辑操作"), Some("Index Seek"));
    assert_eq!(field("对象"), Some("dbo.users · index: PK_users"));
    assert_eq!(field("估算行数"), Some("2"));
    assert_eq!(field("估算代价"), Some("0.01"));
    assert_eq!(field("估算 CPU"), Some("0.001"));
    assert_eq!(field("估算 I/O"), Some("0.002"));
    assert_eq!(field("实际行数"), Some("5"));
    assert_eq!(field("实际读取行数"), Some("6"));
    assert_eq!(field("实际耗时"), Some("4 ms"));
    assert_eq!(field("实际 CPU"), Some("2 ms"));
    assert_eq!(field("实际执行次数"), Some("1"));
    assert_eq!(field("实际逻辑读"), Some("12"));
    assert_eq!(field("实际物理读"), Some("3"));

    view.clear_selection();
    assert!(view.selected_node_detail().is_none());
}

#[test]
fn mssql_plan_summary_includes_statement_parallel_memory_waits_and_indexes() {
    let view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
    assert!(view.parallel());
    assert_eq!(view.degree_of_parallelism(), Some(4));
    assert_eq!(view.warnings_count(), 1);
    let value = |label: &str| {
        view.summary_items()
            .iter()
            .find(|(item_label, _)| item_label == label)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(value("语句类型"), Some("SELECT"));
    assert_eq!(value("总代价"), Some("0.02"));
    assert_eq!(value("估算行数"), Some("10"));
    assert_eq!(value("警告"), Some("1"));
    assert_eq!(value("执行耗时"), Some("8 ms"));
    assert_eq!(value("执行 CPU"), Some("3 ms"));
    assert_eq!(value("内存授予"), Some("2.0 MB"));
    assert_eq!(value("内存峰值"), Some("1.0 MB"));
    assert!(
        value("等待")
            .is_some_and(|wait| wait.contains("SOS_SCHEDULER_YIELD 12 ms ×3"))
    );
    assert_eq!(value("并行计划"), Some("是"));
    assert_eq!(value("并行度"), Some("4"));
    assert_eq!(value("并行节点"), Some("1"));
    assert_eq!(value("缺失索引"), Some("1"));
    assert_eq!(value("节点数"), Some("3"));
    assert_eq!(
        view.missing_indexes()[0].column_groups_text(),
        "EQUALITY: user_id · INCLUDE: total"
    );
}

#[test]
fn graph_layout_places_root_left_of_children_and_centers_parent() {
    let rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH orders".into()),
        ],
        vec![
            DbValue::Integer(3),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SEARCH items".into()),
        ],
    ];
    let view = PlanView::from_rows(&rows);
    let slots = layout_graph_slots(
        &view.defs,
        &view.roots,
        &view.children,
        &HashSet::new(),
    );
    let root = slots[&1];
    let first = slots[&2];
    let second = slots[&3];
    assert!(root.pos.x < first.pos.x);
    assert!(root.pos.x < second.pos.x);
    assert!((first.pos.x - second.pos.x).abs() < 0.01);
    assert!(first.pos.y < second.pos.y);
    assert!(
        (second.pos.y - first.pos.y) >= GRAPH_NODE_HEIGHT + GRAPH_GAP_Y - 0.01
    );
    assert!(root.pos.y > first.pos.y && root.pos.y < second.pos.y);
    let child_center_y = (first.pos.y + second.pos.y) / 2.0;
    assert!((root.pos.y - child_center_y).abs() < 0.01);

    let collapsed: HashSet<i64> = [1].into_iter().collect();
    let slots = layout_graph_slots(&view.defs, &view.roots, &view.children, &collapsed);
    assert!(slots.contains_key(&1));
    assert!(!slots.contains_key(&2));
    assert!(!slots.contains_key(&3));
}

#[test]
fn graph_auto_collapses_deep_nodes_for_large_plans() {
    let mut rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN root".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text("SCAN depth1".into()),
        ],
        vec![
            DbValue::Integer(3),
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Text("SCAN depth2".into()),
        ],
        vec![
            DbValue::Integer(4),
            DbValue::Integer(3),
            DbValue::Integer(0),
            DbValue::Text("SCAN depth3".into()),
        ],
        vec![
            DbValue::Integer(5),
            DbValue::Integer(4),
            DbValue::Integer(0),
            DbValue::Text("SCAN depth4".into()),
        ],
    ];
    for index in 0..1001 {
        rows.push(vec![
            DbValue::Integer(10 + index),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Text(format!("SCAN leaf {index}")),
        ]);
    }
    let mut view = PlanView::from_rows(&rows);
    assert!(view.node_count() > 1000);
    assert!(view.collapsed_nodes.contains(&4));
    assert!(!view.collapsed_nodes.contains(&3));
    assert!(!view.collapsed_nodes.contains(&5));
    assert!(!view.collapsed_nodes.contains(&1));
    let slots = layout_graph_slots(
        &view.defs,
        &view.roots,
        &view.children,
        &view.collapsed_nodes,
    );
    assert!(slots.contains_key(&4));
    assert!(!slots.contains_key(&5));

    view.toggle_graph_node_collapse(4);
    assert!(!view.collapsed_nodes.contains(&4));
    let slots = layout_graph_slots(
        &view.defs,
        &view.roots,
        &view.children,
        &view.collapsed_nodes,
    );
    assert!(slots.contains_key(&5));
}

#[test]
fn search_match_count_counts_matches_across_details() {
    let mut view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
    assert_eq!(view.search_match_count(""), 0);
    assert_eq!(view.search_match_count("   "), 0);
    assert_eq!(view.search_match_count("NESTED"), 1);
    assert_eq!(view.search_match_count("USERS"), 1);
    assert_eq!(view.search_match_count("隐式转换"), 1);
    assert_eq!(view.search_match_count("no-such-node"), 0);

    view.search = "NESTED".into();
    view.apply_search();
    let root = view
        .snarl
        .nodes()
        .find(|node| node.operation == "Nested Loops")
        .unwrap();
    assert!(root.matched);
    assert!(!root.dimmed);
    let child = view
        .snarl
        .nodes()
        .find(|node| node.operation == "Clustered Index Seek")
        .unwrap();
    assert!(!child.matched);
    assert!(child.dimmed);
}

#[test]
fn exports_left_to_right_svg_with_arrows_rows_and_warning_border() {
    let view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
    let svg = view.to_svg();
    assert!(svg.contains("<marker id=\"plan-arrow\""));
    assert!(svg.contains("marker-end=\"url(#plan-arrow)\""));
    assert!(svg.contains("stroke=\"#fbbf24\""));
    assert!(svg.contains("SELECT"));
    assert!(svg.contains("Nested Loops"));
    assert!(svg.contains("Clustered Index Seek"));
    assert!(svg.contains("dbo.users.PK_users"));
    assert!(svg.contains("50%"));
    assert!(svg.contains(">5</text>"));
    let root_at = svg.find("<g><rect x=\"24.0\"").unwrap();
    let joined_at = svg.find("<g><rect x=\"304.0\"").unwrap();
    let leaf_at = svg.find("<g><rect x=\"584.0\"").unwrap();
    assert!(root_at < joined_at, "SELECT root must be placed left of its child");
    assert!(joined_at < leaf_at, "nested loops must be left of its leaf");

    let single = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.01" StatementEstRows="1">
        <QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
        </QueryPlan>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let single_view = PlanView::from_mssql_showplan_xml(single).unwrap();
    let svg = single_view.to_svg();
    let select_at = svg.find(">SELECT</text>").expect("SELECT root title");
    let scan_at = svg.find(">Clustered Index Scan</text>").unwrap();
    assert!(select_at < scan_at);
    assert!(svg.contains(">0% · 1 行</text>"));
}

#[test]
fn sums_mssql_actual_rows_across_parallel_threads() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
      <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
             EstimateRows="10" EstimatedTotalSubtreeCost="0.02" Parallel="1">
        <RunTimeInformation>
          <RunTimeCountersPerThread Thread="0" ActualRows="3" ActualElapsedms="2" ActualExecutions="1" />
          <RunTimeCountersPerThread Thread="1" ActualRows="4" ActualElapsedms="5" ActualExecutions="1" />
        </RunTimeInformation>
      </RelOp>
    </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    let def = &view.defs[0];
    assert_eq!(def.actual_rows, Some(7.0));
    assert_eq!(def.actual_time_ms, Some(5.0));
    assert_eq!(def.effective_rows(), Some(7.0));
}

#[test]
fn adds_select_statement_root_for_mssql_select() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.01" StatementEstRows="10">
        <QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Table Scan" LogicalOp="Table Scan"
                 EstimateRows="10" EstimatedTotalSubtreeCost="0.01" />
        </QueryPlan>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let mut view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    assert_eq!(view.node_count(), 2);
    assert_eq!(view.roots.len(), 1);
    let root = &view.defs[0];
    let child = &view.defs[1];
    let root_id = root.id;
    assert_eq!(root.operation, "SELECT");
    assert_eq!(root.parent, 0);
    assert_eq!(root.depth, 0);
    assert_eq!(root.estimated_rows, Some(10.0));
    assert_eq!(root.cost, Some(0.01));
    assert_eq!(root.cost_percent, Some(0.0));
    assert_eq!(operation_chip(&root.operation), "SQL");
    assert_eq!(child.operation, "Table Scan");
    assert_eq!(child.parent, root.id);
    assert_eq!(child.depth, 1);
    assert_eq!(child.cost_percent, Some(100.0));

    let slots = layout_graph_slots(
        &view.defs,
        &view.roots,
        &view.children,
        &HashSet::new(),
    );
    assert!(slots[&root.id].pos.x < slots[&child.id].pos.x);

    let summary_value = |label: &str| {
        view.summary_items()
            .iter()
            .find(|(item_label, _)| item_label == label)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(summary_value("语句类型"), Some("SELECT"));
    assert_eq!(summary_value("节点数"), Some("2"));

    view.select_node(root_id);
    let detail = view.selected_node_detail().unwrap();
    assert_eq!(detail.operation, "SELECT");
    assert_eq!(detail.rows, Some(10.0));
    assert_eq!(detail.cost, Some(0.01));
    assert_eq!(detail.cost_percent, Some(0.0));
    assert!(
        detail
            .fields
            .iter()
            .any(|(label, value)| label == "估算行数" && value == "10")
    );
}

#[test]
fn fit_graph_transform_centers_bounds_in_viewport_rect() {
    let bounds = Rect::from_min_size(pos2(28.0, 28.0), vec2(272.0, 84.0));
    let viewport = Rect::from_min_size(pos2(100.0, 300.0), vec2(800.0, 360.0));
    let transform = fit_graph_transform(bounds, viewport);
    assert_eq!(transform.scaling, 1.0);
    let center = transform * bounds.center();
    assert!((center.x - viewport.center().x).abs() < 0.01);
    assert!((center.y - viewport.center().y).abs() < 0.01);

    let big_bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(2400.0, 400.0));
    let scaled = fit_graph_transform(big_bounds, viewport);
    assert!(scaled.scaling > 0.31 && scaled.scaling < 0.33);
    let scaled_center = scaled * big_bounds.center();
    assert!((scaled_center.x - viewport.center().x).abs() < 0.01);
    assert!((scaled_center.y - viewport.center().y).abs() < 0.01);
}

#[test]
fn missing_index_exposes_equality_inequality_include_groups() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple><QueryPlan>
        <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
        <MissingIndexes><MissingIndexGroup Impact="75">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[orders]">
            <ColumnGroup Usage="EQUALITY"><Column Name="[a]" /></ColumnGroup>
            <ColumnGroup Usage="INEQUALITY"><Column Name="[b]" /></ColumnGroup>
            <ColumnGroup Usage="INCLUDE"><Column Name="[c]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup></MissingIndexes>
      </QueryPlan></StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
    assert_eq!(
        view.missing_indexes()[0].column_groups_text(),
        "EQUALITY: a · INEQUALITY: b · INCLUDE: c"
    );

    let only_equality = r#"<ShowPlanXML><MissingIndexes>
        <MissingIndexGroup Impact="20">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[t]">
            <ColumnGroup Usage="EQUALITY"><Column Name="[id]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup>
    </MissingIndexes></ShowPlanXML>"#;
    let indexes = parse_missing_indexes(only_equality);
    assert_eq!(indexes[0].column_groups_text(), "EQUALITY: id");
}
