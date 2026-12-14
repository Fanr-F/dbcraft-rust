use craftdb_core::{DbValue, MssqlConfig, MssqlSession, ParamStatement, Session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("CRAFTDB_MSSQL_HOST")?;
    let port: u16 = std::env::var("CRAFTDB_MSSQL_PORT")
        .unwrap_or_else(|_| "1433".to_string())
        .parse()?;
    let user = std::env::var("CRAFTDB_MSSQL_USER")?;
    let password = std::env::var("CRAFTDB_MSSQL_PASSWORD")?;
    let database = std::env::var("CRAFTDB_MSSQL_DATABASE").ok();
    let instance = std::env::var("CRAFTDB_MSSQL_INSTANCE")
        .ok()
        .filter(|value| !value.is_empty());

    let session = MssqlSession::connect(MssqlConfig {
        host,
        port,
        user,
        password,
        database,
        instance,
    })?;

    session.execute(
        "IF OBJECT_ID(N'dbo.craftdb_edit_probe', N'U') IS NOT NULL \
         DROP TABLE dbo.craftdb_edit_probe",
        1,
    )?;
    session.execute(
        "CREATE TABLE dbo.craftdb_edit_probe ( \
             id INT IDENTITY(1,1) PRIMARY KEY, \
             name NVARCHAR(50) NOT NULL, \
             note NVARCHAR(50) NULL, \
             created_at DATETIME2 DEFAULT SYSDATETIME() \
         )",
        1,
    )?;
    session.execute_params(
        "INSERT INTO [dbo].[craftdb_edit_probe] ([name], [note]) VALUES (?, ?)",
        &[DbValue::Text("old".into()), DbValue::Text("n1".into())],
    )?;
    session.execute_params(
        "INSERT INTO [dbo].[craftdb_edit_probe] ([name], [note]) VALUES (?, ?)",
        &[DbValue::Text("second".into()), DbValue::Null],
    )?;

    let selected = session.execute(
        "SELECT id, name, note FROM dbo.craftdb_edit_probe ORDER BY id",
        10,
    )?;
    println!("rows={:?}", selected.rows);
    let id = match selected.rows.first().and_then(|row| row.first()) {
        Some(DbValue::Integer(id)) => *id,
        other => return Err(format!("unexpected probe id: {other:?}").into()),
    };

    let updated = session.execute_params(
        "UPDATE [dbo].[craftdb_edit_probe] SET [name] = ? \
         WHERE [id] = ? AND ([name] = ? OR ([name] IS NULL AND ? IS NULL))",
        &[
            DbValue::Text("updated".into()),
            DbValue::Integer(id),
            DbValue::Text("old".into()),
            DbValue::Text("old".into()),
        ],
    )?;
    let stale = session.execute_params(
        "UPDATE [dbo].[craftdb_edit_probe] SET [name] = ? \
         WHERE [id] = ? AND ([name] = ? OR ([name] IS NULL AND ? IS NULL))",
        &[
            DbValue::Text("stale".into()),
            DbValue::Integer(id),
            DbValue::Text("old".into()),
            DbValue::Text("old".into()),
        ],
    )?;
    println!(
        "edit affected={:?} stale={:?}",
        updated.affected_rows, stale.affected_rows
    );

    session.execute_params(
        "UPDATE dbo.craftdb_edit_probe SET name = ? WHERE id = ?",
        &[DbValue::Text("batch-old".into()), DbValue::Integer(id)],
    )?;
    let batch = session.execute_params_batch(&[
        ParamStatement::expect_one(
            "UPDATE [dbo].[craftdb_edit_probe] SET [name] = ? \
             WHERE [id] = ? AND ([name] = ? OR ([name] IS NULL AND ? IS NULL))",
            vec![
                DbValue::Text("batch-new".into()),
                DbValue::Integer(id),
                DbValue::Text("batch-old".into()),
                DbValue::Text("batch-old".into()),
            ],
        ),
        ParamStatement::expect_one(
            "UPDATE [dbo].[craftdb_edit_probe] SET [name] = ? \
             WHERE [id] = ? AND ([name] = ? OR ([name] IS NULL AND ? IS NULL))",
            vec![
                DbValue::Text("batch-bad".into()),
                DbValue::Integer(id),
                DbValue::Text("missing".into()),
                DbValue::Text("missing".into()),
            ],
        ),
    ]);
    let after_batch = session.execute_params(
        "SELECT name FROM dbo.craftdb_edit_probe WHERE id = ?",
        &[DbValue::Integer(id)],
    )?;
    println!(
        "batch={batch:?} after_batch={:?}",
        after_batch.rows.first().and_then(|row| row.first())
    );

    session.execute(
        "IF OBJECT_ID(N'dbo.craftdb_default_probe', N'U') IS NOT NULL \
         DROP TABLE dbo.craftdb_default_probe",
        1,
    )?;
    session.execute(
        "CREATE TABLE dbo.craftdb_default_probe (id INT IDENTITY(1,1) PRIMARY KEY)",
        1,
    )?;
    session.execute(
        "INSERT INTO [dbo].[craftdb_default_probe] DEFAULT VALUES",
        1,
    )?;
    let default_row = session.execute("SELECT id FROM dbo.craftdb_default_probe", 1)?;
    println!("default_insert={:?}", default_row.rows);

    session.execute(
        "DROP TABLE dbo.craftdb_edit_probe; \
         DROP TABLE dbo.craftdb_default_probe",
        1,
    )?;
    Ok(())
}
