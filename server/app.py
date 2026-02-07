import os
from flask import Flask, request, jsonify
from flask_cors import CORS
from azure.cosmos import CosmosClient, exceptions

app = Flask(__name__)
CORS(app)

COSMOS_ENDPOINT = os.environ.get("COSMOS_ENDPOINT")
COSMOS_KEY = os.environ.get("COSMOS_KEY")
COSMOS_DATABASE = os.environ.get("COSMOS_DATABASE")
COSMOS_CONTAINER = os.environ.get("COSMOS_CONTAINER")

client = None
container = None

def get_container():
    global client, container
    if container is None:
        if not all([COSMOS_ENDPOINT, COSMOS_KEY, COSMOS_DATABASE, COSMOS_CONTAINER]):
            raise ValueError(
                "Missing required environment variables: "
                "COSMOS_ENDPOINT, COSMOS_KEY, COSMOS_DATABASE, COSMOS_CONTAINER"
            )
        client = CosmosClient(COSMOS_ENDPOINT, COSMOS_KEY)
        database = client.get_database_client(COSMOS_DATABASE)
        container = database.get_container_client(COSMOS_CONTAINER)
    return container


def query_by_type(device_id: str, data_type: str):
    if not device_id:
        return jsonify({"error": "deviceId query parameter is required"}), 400
    
    try:
        container_client = get_container()
        
        query = """
            SELECT TOP 20 *
            FROM c
            WHERE c.deviceId = @deviceId AND c.type = @type
            ORDER BY c.enqueuedTime DESC
        """
        
        parameters = [
            {"name": "@deviceId", "value": device_id},
            {"name": "@type", "value": data_type}
        ]
        
        items = list(
            container_client.query_items(
                query=query,
                parameters=parameters,
                enable_cross_partition_query=True
            )
        )
        
        return jsonify(items), 200
        
    except ValueError as e:
        return jsonify({"error": str(e)}), 500
    except exceptions.CosmosHttpResponseError as e:
        return jsonify({"error": f"CosmosDB error: {e.message}"}), 500
    except Exception as e:
        return jsonify({"error": f"Unexpected error: {str(e)}"}), 500


@app.route("/sensor-data", methods=["GET"])
def get_sensor_data():
    device_id = request.args.get("deviceId")
    return query_by_type(device_id, "sensor_data")


@app.route("/weather-prediction", methods=["GET"])
def get_weather_prediction():
    device_id = request.args.get("deviceId")
    
    if not device_id:
        return jsonify({"error": "deviceId query parameter is required"}), 400
    
    try:
        container_client = get_container()
        
        query = """
            SELECT TOP 1 *
            FROM c
            WHERE c.deviceId = @deviceId AND c.type = @type
            ORDER BY c.enqueuedTime DESC
        """
        
        parameters = [
            {"name": "@deviceId", "value": device_id},
            {"name": "@type", "value": "weather_prediction"}
        ]
        
        items = list(
            container_client.query_items(
                query=query,
                parameters=parameters,
                enable_cross_partition_query=True
            )
        )
        
        return jsonify(items[0] if items else None), 200
        
    except ValueError as e:
        return jsonify({"error": str(e)}), 500
    except exceptions.CosmosHttpResponseError as e:
        return jsonify({"error": f"CosmosDB error: {e.message}"}), 500
    except Exception as e:
        return jsonify({"error": f"Unexpected error: {str(e)}"}), 500

if __name__ == "__main__":
    port = int(os.environ.get("PORT", 5050))
    app.run(host="0.0.0.0", port=port, debug=os.environ.get("DEBUG", "false").lower() == "true")
