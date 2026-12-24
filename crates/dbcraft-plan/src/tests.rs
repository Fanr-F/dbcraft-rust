use super::*;

#[test]
fn builds_models_from_sqlite_rows() {
    let rows = vec![
        vec![
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN users (cost=0.8)".into()),
        ],
        vec![
            DbValue::Integer(6),
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Text("SEARCH orders USING INDEX idx_user (cost=0.2)".into()),
        ],
    ];
    let data = PlanData::from_rows(&rows);
    assert_eq!(data.node_count, 2);
    assert_eq!(data.roots, vec![2]);
    assert_eq!(data.children.get(&2), Some(&vec![6]));
    assert_eq!(data.total_cost, Some(0.8));
    assert_eq!(data.defs[0].operation, "SCAN users");
    assert!(data.defs[1].operation.contains("SEARCH orders"));
}

#[test]
fn builds_models_from_mysql_json_and_analyze() {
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
    let data = PlanData::from_mysql_json(json).unwrap();
    assert_eq!(data.node_count, 3);
    assert_eq!(data.total_cost, Some(1.2));
    assert_eq!(data.raw_extension, "json");
    assert!(
        data.summary
            .iter()
            .any(|(label, value)| label == "查询代价" && value == "1.20")
    );
    let scan = data
        .defs
        .iter()
        .find(|def| def.operation == "Table Scan")
        .expect("ALL access type becomes Table Scan");
    assert_eq!(scan.object.as_deref(), Some("users"));
    assert_eq!(scan.estimated_rows, Some(2.0));

    let text = "-> Nested loop inner join  (cost=0.70 rows=1) (actual time=0.065..0.072 rows=1 loops=1)\n    -> Table scan on o  (cost=0.35 rows=1) (actual time=0.012..0.020 rows=1 loops=1)\n";
    let analyze = PlanData::from_mysql_analyze(text).unwrap();
    assert_eq!(analyze.node_count, 2);
    assert_eq!(analyze.roots, vec![1]);
}

#[test]
fn builds_models_from_mssql_showplan() {
    let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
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
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01">
              <RunTimeInformation>
                <RunTimeCountersPerThread Thread="0" ActualRows="5" ActualExecutions="1"
                                          ActualTotalTime="0.04" />
              </RunTimeInformation>
            </RelOp>
          </RelOp>
          <WaitStats>
            <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
          </WaitStats>
        </QueryPlan>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#;
    let data = PlanData::from_mssql_showplan_xml(xml).unwrap();
    assert_eq!(data.node_count, 3);
    assert_eq!(data.raw_extension, "sqlplan");
    assert_eq!(data.degree_of_parallelism, Some(4));
    assert!(data.parallel);
    assert_eq!(data.missing_indexes.len(), 1);
    assert_eq!(data.missing_indexes[0].table_label(), "fanr.dbo.orders");
    assert!(data.missing_indexes[0].create_sql().contains("INCLUDE ([total])"));
    assert!(data.defs.iter().any(|def| def.detail.contains("actual rows: 5")));
    assert!(data.info.iter().any(|line| line == "DOP: 4"));
    assert!(
        data.summary
            .iter()
            .any(|(label, value)| label == "并行度" && value == "4")
    );
}

#[test]
fn compares_plan_snapshots() {
    let before = PlanData::from_rows(&[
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

    let after = PlanData::from_rows(&[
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
}

#[test]
fn parses_missing_indexes_and_plan_cost() {
    let xml = r#"<ShowPlanXML><MissingIndexes>
        <MissingIndexGroup Impact="10">
          <MissingIndex Database="[db]" Schema="[dbo]" Table="[t]">
            <ColumnGroup Usage="INCLUDE"><Column Name="[x]" /></ColumnGroup>
          </MissingIndex>
        </MissingIndexGroup>
    </MissingIndexes></ShowPlanXML>"#;
    assert!(parse_missing_indexes(xml).is_empty());
    assert_eq!(parse_cost("scan\ncost: 0.2500"), Some(0.25));
    assert_eq!(parse_cost("Nested loop (cost=1.20 rows=1)"), Some(1.2));
    assert_eq!(parse_cost("SCAN users"), None);
}
